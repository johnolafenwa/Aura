//! Keeps the memory of long agent conversations so that every prompt fits a token budget.
//!
//! The newest messages stay word for word. Old tool results are cut short first, then
//! the oldest messages leave: each adds its most telling sentence to a short summary
//! and goes to an archive. Each question also brings back the archived messages that
//! match it best, ranked with BM25.
use std::collections::{HashMap, HashSet, VecDeque};

const RECENT_BUDGET: usize = 700;
const SUMMARY_BUDGET: usize = 150;
const LOOKUP_BUDGET: usize = 250;
const CUT_WORDS: usize = 12;
const COMMON: [&str; 12] = [
    "the", "a", "to", "and", "is", "of", "it", "for", "in", "we", "with", "that",
];
const STARTS: [&str; 16] = [
    "b", "br", "c", "d", "f", "gl", "h", "k", "l", "m", "n", "p", "s", "st", "t", "w",
];
const MIDDLES: [&str; 8] = ["a", "e", "i", "o", "u", "ai", "ee", "ou"];

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> usize {
        self.0 = self.0 * 48271 % 2147483647;
        self.0 as usize
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Role {
    User,
    Assistant,
    Tool,
}

impl Role {
    fn name(self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::Tool => "tool",
        }
    }
}

#[derive(Clone)]
struct Message {
    number: usize,
    role: Role,
    text: String,
}

fn push_word(text: &mut String, id: usize) {
    text.push_str(STARTS[id % 16]);
    text.push_str(MIDDLES[id / 16 % 8]);
    text.push_str(STARTS[id / 128 % 16]);
    text.push_str(MIDDLES[id / 7 % 8]);
}

/// Half of the words are common ones, the others belong to the topic.
fn make_text(count: usize, topic: usize, rng: &mut Rng) -> String {
    let mut text = String::new();
    for i in 0..count {
        if i > 0 {
            text.push(' ');
        }
        if rng.next().is_multiple_of(2) {
            text.push_str(COMMON[rng.next() % 12]);
        } else {
            let first = rng.next();
            push_word(&mut text, topic * 37 + first % (1 + rng.next() % 60));
        }
        if i == count - 1 || rng.next().is_multiple_of(9) {
            text.push('.');
        }
    }
    text
}

/// The topic changes now and then, and earlier topics come back.
fn make_conversation(rng: &mut Rng) -> Vec<Message> {
    let mut messages = Vec::new();
    let first_topic = rng.next() % 40;
    let mut topic = first_topic;
    let mut add = |role, text| {
        messages.push(Message {
            number: messages.len(),
            role,
            text,
        });
    };
    for _ in 0..40 + rng.next() % 120 {
        if rng.next().is_multiple_of(8) {
            topic = first_topic + rng.next() % 12;
        }
        add(Role::User, make_text(6 + rng.next() % 20, topic, rng));
        if rng.next().is_multiple_of(3) {
            add(Role::Tool, make_text(40 + rng.next() % 160, topic, rng));
        }
        add(Role::Assistant, make_text(20 + rng.next() % 60, topic, rng));
    }
    messages
}

/// About one token for every four letters.
fn count_tokens(text: &str) -> usize {
    text.split(' ').map(|word| word.len().div_ceil(4)).sum()
}

/// The words worth looking up.
fn key_words(text: &str) -> Vec<&str> {
    text.split(' ')
        .map(|part| part.trim_end_matches('.'))
        .filter(|word| !word.is_empty() && !COMMON.contains(word))
        .collect()
}

struct Posting {
    place: usize,
    times: usize,
}

#[derive(Default)]
struct Archive {
    messages: Vec<Message>,
    lengths: Vec<usize>,
    total_length: usize,
    index: HashMap<String, Vec<Posting>>,
}

impl Archive {
    fn add(&mut self, message: Message) {
        let words = key_words(&message.text);
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for word in &words {
            *counts.entry(word).or_insert(0) += 1;
        }
        let place = self.messages.len();
        for (word, times) in counts {
            let posting = Posting { place, times };
            match self.index.get_mut(word) {
                Some(postings) => postings.push(posting),
                None => {
                    self.index.insert(word.to_string(), vec![posting]);
                }
            }
        }
        self.lengths.push(words.len());
        self.total_length += words.len();
        self.messages.push(message);
    }

    /// How rare a word is in the archive.
    fn weight(&self, word: &str) -> f64 {
        let found = self.index.get(word).map_or(0, Vec::len);
        let weight = ((self.messages.len() as f64 + 1.0) / (found as f64 + 0.5)).ln();
        (weight * 1000000.0 + 0.5).floor() / 1000000.0
    }

    /// The places of the messages that match best, best first.
    fn search(&self, question: &str) -> Vec<usize> {
        let average = self.total_length as f64 / self.messages.len() as f64;
        let mut scores: HashMap<usize, f64> = HashMap::new();
        let mut seen = HashSet::new();
        for word in key_words(question) {
            let Some(postings) = self.index.get(word) else {
                continue;
            };
            if !seen.insert(word) {
                continue;
            }
            let weight = self.weight(word);
            for posting in postings {
                let times = posting.times as f64;
                let length = self.lengths[posting.place] as f64;
                let score = weight * times * 2.2 / (times + 1.2 * (0.25 + 0.75 * length / average));
                *scores.entry(posting.place).or_insert(0.0) += score;
            }
        }
        let mut ranked: Vec<(usize, f64)> = scores.into_iter().collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        ranked.iter().take(5).map(|&(place, _)| place).collect()
    }
}

struct Line {
    text: String,
    tokens: usize,
    score: f64,
}

#[derive(Default)]
struct Memory {
    recent: VecDeque<Message>,
    recent_tokens: usize,
    summary: Vec<Line>,
    summary_tokens: usize,
    archive: Archive,
}

impl Memory {
    fn add(&mut self, message: &Message) {
        self.recent_tokens += count_tokens(&message.text);
        self.recent.push_back(message.clone());
        if self.recent_tokens > RECENT_BUDGET {
            self.cut_tool_results();
        }
        while self.recent_tokens > RECENT_BUDGET && self.recent.len() > 1 {
            let oldest = self.recent.pop_front().unwrap();
            self.recent_tokens -= count_tokens(&oldest.text);
            self.summarise(&oldest.text);
            self.archive.add(oldest);
        }
    }

    /// Shortens the tool results before the last four messages.
    fn cut_tool_results(&mut self) {
        let old = self.recent.len().saturating_sub(4);
        for message in self.recent.iter_mut().take(old) {
            if message.role != Role::Tool {
                continue;
            }
            let words: Vec<&str> = message.text.split(' ').collect();
            if words.len() <= CUT_WORDS + 1 {
                continue;
            }
            let short = words[..CUT_WORDS].join(" ") + " ...";
            self.recent_tokens -= count_tokens(&message.text);
            self.recent_tokens += count_tokens(&short);
            message.text = short;
        }
    }

    /// Keeps the sentence with the rarest words, and drops the weakest lines that no longer fit.
    fn summarise(&mut self, text: &str) {
        let mut best = ("", -1.0);
        for sentence in text.split(". ") {
            let words = key_words(sentence);
            if words.len() < 2 {
                continue;
            }
            let sum: f64 = words.iter().map(|word| self.archive.weight(word)).sum();
            let score = sum / (words.len() + 2) as f64;
            if score > best.1 {
                best = (sentence, score);
            }
        }
        let (text, score) = best;
        if text.is_empty() {
            return;
        }
        let tokens = count_tokens(text);
        self.summary_tokens += tokens;
        self.summary.push(Line {
            text: text.to_string(),
            tokens,
            score,
        });
        while self.summary_tokens > SUMMARY_BUDGET {
            let mut weakest = 0;
            for (i, line) in self.summary.iter().enumerate() {
                if line.score < self.summary[weakest].score {
                    weakest = i;
                }
            }
            self.summary_tokens -= self.summary.remove(weakest).tokens;
        }
    }

    fn prompt(&self, question: &str) -> String {
        let mut parts = vec!["system: Use the notes and earlier messages below.".to_string()];
        parts.extend(
            self.summary
                .iter()
                .map(|line| format!("note: {}", line.text)),
        );
        let mut left = LOOKUP_BUDGET;
        for place in self.archive.search(question) {
            let message = &self.archive.messages[place];
            let tokens = count_tokens(&message.text);
            if tokens <= left {
                left -= tokens;
                parts.push(format!("earlier {}: {}", message.number, message.text));
            }
        }
        for message in &self.recent {
            parts.push(format!("{}: {}", message.role.name(), message.text));
        }
        parts.join("\n")
    }
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng(389);
    let conversations: Vec<Vec<Message>> =
        (0..count).map(|_| make_conversation(&mut rng)).collect();
    let (mut messages, mut prompts, mut size) = (0, 0, 0);
    let (mut longest, mut archived, mut checksum) = (0, 0, 0u64);
    for conversation in &conversations {
        let mut memory = Memory::default();
        for message in conversation {
            memory.add(message);
            if message.role == Role::User {
                let prompt = memory.prompt(&message.text);
                prompts += 1;
                size += prompt.len();
                longest = longest.max(count_tokens(&prompt));
                for word in prompt.split(' ') {
                    checksum = (checksum * 31 + word.len() as u64) % 1000000007;
                }
            }
        }
        messages += conversation.len();
        archived += memory.archive.messages.len();
        for byte in memory.prompt("").bytes() {
            checksum = (checksum * 31 + u64::from(byte)) % 1000000007;
        }
    }
    println!(
        "conversation_memory conversations={count} messages={messages} prompts={prompts} bytes={size} longest={longest} archived={archived} checksum={checksum}"
    );
}

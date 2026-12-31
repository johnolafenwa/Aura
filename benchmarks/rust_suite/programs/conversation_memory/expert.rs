//! Keeps the memory of long agent conversations so that every prompt fits a token budget.
//!
//! Each message is split into numbered words once, and everything after that works on
//! the numbers. Texts are borrowed, the lists for each word are kept between
//! conversations, and scores go in a flat list with one place for each message.
use hashbrown::HashMap;
use std::collections::VecDeque;
use std::fmt::Write;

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

#[derive(Clone, Copy)]
struct Word {
    /// Below 12 for the common words.
    id: u32,
    start: u32,
    /// Counts the full stop.
    length: u16,
    stop: bool,
}

impl Word {
    fn tokens(self) -> usize {
        usize::from(self.length).div_ceil(4)
    }
}

/// A piece of a message, with " ..." after it if it was cut.
#[derive(Clone, Copy)]
struct Piece<'a> {
    text: &'a str,
    cut: bool,
    tokens: usize,
}

impl Piece<'_> {
    fn write(&self, out: &mut String) {
        out.push_str(self.text);
        if self.cut {
            out.push_str(" ...");
        }
    }
}

#[derive(Clone, Copy)]
struct Entry<'a> {
    number: usize,
    role: Role,
    piece: Piece<'a>,
    /// Where the words are in the list of all words of the conversation.
    words: (usize, usize),
}

#[derive(Default)]
struct Memory<'a> {
    ids: HashMap<&'a str, u32>,
    words: Vec<Word>,
    recent: VecDeque<Entry<'a>>,
    recent_tokens: usize,
    summary: Vec<(Piece<'a>, f64)>,
    summary_tokens: usize,
    archive: Vec<Entry<'a>>,
    lengths: Vec<f64>,
    total_length: usize,
    /// For each word, the archived messages that hold it and how often.
    index: Vec<Vec<(u32, u32)>>,
    /// For each word, the last question that asked for it.
    asked: Vec<u32>,
    questions: u32,
    scores: Vec<f64>,
}

impl<'a> Memory<'a> {
    fn clear(&mut self) {
        for word in &self.words {
            self.index[word.id as usize].clear();
        }
        self.words.clear();
        self.recent.clear();
        self.recent_tokens = 0;
        self.summary.clear();
        self.summary_tokens = 0;
        self.archive.clear();
        self.lengths.clear();
        self.total_length = 0;
    }

    fn split(&mut self, text: &'a str) -> Entry<'a> {
        let first = self.words.len();
        let bytes = text.as_bytes();
        let mut tokens = 0;
        let mut start = 0;
        while start < bytes.len() {
            let mut end = start;
            while end < bytes.len() && bytes[end] != b' ' {
                end += 1;
            }
            let stop = bytes[end - 1] == b'.';
            let next = self.ids.len() as u32;
            let id = *self
                .ids
                .entry(&text[start..end - usize::from(stop)])
                .or_insert(next);
            if id == next {
                self.index.push(Vec::new());
                self.asked.push(0);
            }
            let word = Word {
                id,
                start: start as u32,
                length: (end - start) as u16,
                stop,
            };
            tokens += word.tokens();
            self.words.push(word);
            start = end + 1;
        }
        Entry {
            number: 0,
            role: Role::User,
            piece: Piece {
                text,
                cut: false,
                tokens,
            },
            words: (first, self.words.len()),
        }
    }

    fn add(&mut self, message: &'a Message) {
        let entry = Entry {
            number: message.number,
            role: message.role,
            ..self.split(&message.text)
        };
        self.recent_tokens += entry.piece.tokens;
        self.recent.push_back(entry);
        if self.recent_tokens > RECENT_BUDGET {
            self.cut_tool_results();
        }
        while self.recent_tokens > RECENT_BUDGET && self.recent.len() > 1 {
            let oldest = self.recent.pop_front().unwrap();
            self.recent_tokens -= oldest.piece.tokens;
            self.summarise(&oldest);
            self.store(oldest);
        }
    }

    /// Shortens the tool results before the last four messages.
    fn cut_tool_results(&mut self) {
        let old = self.recent.len().saturating_sub(4);
        for entry in self.recent.iter_mut().take(old) {
            let (first, last) = entry.words;
            if entry.role != Role::Tool || entry.piece.cut || last - first <= CUT_WORDS + 1 {
                continue;
            }
            let kept = &self.words[first..first + CUT_WORDS];
            let end = kept[CUT_WORDS - 1].start as usize + usize::from(kept[CUT_WORDS - 1].length);
            let tokens = kept.iter().map(|word| word.tokens()).sum::<usize>() + 1;
            self.recent_tokens = self.recent_tokens + tokens - entry.piece.tokens;
            entry.words = (first, first + CUT_WORDS);
            entry.piece = Piece {
                text: &entry.piece.text[..end],
                cut: true,
                tokens,
            };
        }
    }

    /// How rare a word is in the archive.
    fn weight(&self, id: u32) -> f64 {
        let found = self.index[id as usize].len();
        let weight = ((self.archive.len() as f64 + 1.0) / (found as f64 + 0.5)).ln();
        (weight * 1000000.0 + 0.5).floor() / 1000000.0
    }

    /// Keeps the sentence with the rarest words, and drops the weakest lines that no longer fit.
    fn summarise(&mut self, entry: &Entry<'a>) {
        let words = &self.words[entry.words.0..entry.words.1];
        let mut best = (0, 0, -1.0);
        let mut first = 0;
        let (mut sum, mut known) = (0.0, 0);
        for (i, word) in words.iter().enumerate() {
            if word.id >= 12 {
                sum += self.weight(word.id);
                known += 1;
            }
            if word.stop || i + 1 == words.len() {
                let score = sum / f64::from(known + 2);
                if known >= 2 && score > best.2 {
                    best = (first, i + 1, score);
                }
                first = i + 1;
                (sum, known) = (0.0, 0);
            }
        }
        let (first, last, score) = best;
        if last == 0 {
            return;
        }
        let ending = words[last - 1];
        let inside = last < words.len() || entry.piece.cut;
        // The full stop and the space after it part two sentences and belong to neither.
        let length = usize::from(ending.length) - usize::from(inside && ending.stop);
        let cut = entry.piece.cut && last == words.len() && !ending.stop;
        let line = Piece {
            text: &entry.piece.text[words[first].start as usize..ending.start as usize + length],
            cut,
            tokens: words[first..last - 1]
                .iter()
                .map(|w| w.tokens())
                .sum::<usize>()
                + length.div_ceil(4)
                + usize::from(cut),
        };
        self.summary_tokens += line.tokens;
        self.summary.push((line, score));
        while self.summary_tokens > SUMMARY_BUDGET {
            let mut weakest = 0;
            for (i, line) in self.summary.iter().enumerate() {
                if line.1 < self.summary[weakest].1 {
                    weakest = i;
                }
            }
            self.summary_tokens -= self.summary.remove(weakest).0.tokens;
        }
    }

    fn store(&mut self, entry: Entry<'a>) {
        let place = self.archive.len() as u32;
        let mut length = 0;
        for word in &self.words[entry.words.0..entry.words.1] {
            if word.id < 12 {
                continue;
            }
            length += 1;
            let postings = &mut self.index[word.id as usize];
            match postings.last_mut() {
                Some(last) if last.0 == place => last.1 += 1,
                _ => postings.push((place, 1)),
            }
        }
        self.lengths.push(length as f64);
        self.total_length += length;
        self.archive.push(entry);
    }

    /// The places of the messages that match best, best first.
    fn search(&mut self, question: (usize, usize)) -> [Option<u32>; 5] {
        let average = self.total_length as f64 / self.archive.len() as f64;
        self.questions += 1;
        self.scores.clear();
        self.scores.resize(self.archive.len(), 0.0);
        for at in question.0..question.1 {
            let id = self.words[at].id;
            if id < 12 || self.asked[id as usize] == self.questions {
                continue;
            }
            self.asked[id as usize] = self.questions;
            let weight = self.weight(id);
            for &(place, times) in &self.index[id as usize] {
                let times = f64::from(times);
                let length = self.lengths[place as usize];
                self.scores[place as usize] +=
                    weight * times * 2.2 / (times + 1.2 * (0.25 + 0.75 * length / average));
            }
        }
        // Scores are above 0, because no word is in more messages than there are.
        let mut best = [(0.0, None); 5];
        for (place, &score) in self.scores.iter().enumerate() {
            if score > best[4].0 {
                let mut at = 4;
                while at > 0 && score > best[at - 1].0 {
                    best[at] = best[at - 1];
                    at -= 1;
                }
                best[at] = (score, Some(place as u32));
            }
        }
        best.map(|(_, place)| place)
    }

    fn prompt(&mut self, question: (usize, usize), out: &mut String) {
        out.clear();
        out.push_str("system: Use the notes and earlier messages below.");
        for (line, _) in &self.summary {
            out.push_str("\nnote: ");
            line.write(out);
        }
        let mut left = LOOKUP_BUDGET;
        for place in self.search(question).into_iter().flatten() {
            let entry = &self.archive[place as usize];
            if entry.piece.tokens <= left {
                left -= entry.piece.tokens;
                let _ = write!(out, "\nearlier {}: ", entry.number);
                entry.piece.write(out);
            }
        }
        for entry in &self.recent {
            out.push('\n');
            out.push_str(entry.role.name());
            out.push_str(": ");
            entry.piece.write(out);
        }
    }
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng(389);
    let conversations: Vec<Vec<Message>> =
        (0..count).map(|_| make_conversation(&mut rng)).collect();
    let (mut messages, mut prompts, mut size) = (0, 0, 0);
    let (mut longest, mut archived, mut checksum) = (0, 0, 0u64);
    let mut memory = Memory::default();
    for word in COMMON {
        memory.split(word);
    }
    let mut prompt = String::new();
    for conversation in &conversations {
        memory.clear();
        for message in conversation {
            memory.add(message);
            if message.role == Role::User {
                let question = memory.recent[memory.recent.len() - 1].words;
                memory.prompt(question, &mut prompt);
                prompts += 1;
                size += prompt.len();
                let mut tokens = 0;
                let mut start = 0;
                let ends = memchr::memchr_iter(b' ', prompt.as_bytes());
                for end in ends.chain([prompt.len()]) {
                    checksum = (checksum * 31 + (end - start) as u64) % 1000000007;
                    tokens += (end - start).div_ceil(4);
                    start = end + 1;
                }
                longest = longest.max(tokens);
            }
        }
        messages += conversation.len();
        archived += memory.archive.len();
        memory.prompt((0, 0), &mut prompt);
        for byte in prompt.bytes() {
            checksum = (checksum * 31 + u64::from(byte)) % 1000000007;
        }
    }
    println!(
        "conversation_memory conversations={count} messages={messages} prompts={prompts} bytes={size} longest={longest} archived={archived} checksum={checksum}"
    );
}

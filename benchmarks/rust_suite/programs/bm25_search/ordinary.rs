//! Finds the ten texts that fit a few search words best, as the keyword half of a search
//! engine does: it lists the texts of each word, and rare words count more (BM25).
//!
//! A word with a minus in front must not be in the text.
use std::collections::{HashMap, HashSet};

const TOP: usize = 10;
const SYLLABLES: [&str; 10] = [
    "ka", "lo", "mi", "ter", "su", "ne", "vol", "ri", "da", "phe",
];
/// How fast more of the same word stops to help, and how much long texts lose.
const REPEAT: f64 = 1.2;
const LENGTH: f64 = 0.75;

struct Rng {
    state: usize,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// How often a word is in one text.
struct Posting {
    text: usize,
    count: usize,
}

#[derive(Default)]
struct Index {
    postings: HashMap<String, Vec<Posting>>,
    lengths: Vec<usize>,
    words: usize,
}

impl Index {
    fn add(&mut self, text: &str) {
        let id = self.lengths.len();
        let words = split_words(text);
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for word in &words {
            *counts.entry(word).or_default() += 1;
        }
        for (word, count) in counts {
            let posting = Posting { text: id, count };
            match self.postings.get_mut(word) {
                Some(postings) => postings.push(posting),
                None => {
                    self.postings.insert(word.to_string(), vec![posting]);
                }
            }
        }
        self.lengths.push(words.len());
        self.words += words.len();
    }

    /// The best texts with their scores, best first.
    fn search(&self, question: &str) -> Vec<(f64, usize)> {
        let count = self.lengths.len() as f64;
        let average = self.words as f64 / count;
        let mut scores: HashMap<usize, f64> = HashMap::new();
        let mut banned = HashSet::new();
        for word in split_words(question) {
            if let Some(name) = word.strip_prefix('-') {
                let postings = self.postings.get(name);
                banned.extend(postings.into_iter().flatten().map(|posting| posting.text));
                continue;
            }
            let Some(postings) = self.postings.get(&word) else {
                continue;
            };
            let texts = postings.len() as f64;
            let rarity = (1.0 + (count - texts + 0.5) / (texts + 0.5)).ln();
            for posting in postings {
                let times = posting.count as f64;
                let share = self.lengths[posting.text] as f64 / average;
                let limit = REPEAT * (1.0 - LENGTH + LENGTH * share);
                let score = rarity * (times * (REPEAT + 1.0) / (times + limit));
                *scores.entry(posting.text).or_default() += score;
            }
        }
        let mut best = Vec::with_capacity(TOP + 1);
        for (text, score) in scores {
            if !banned.contains(&text) {
                offer(&mut best, score, text);
            }
        }
        best
    }
}

/// Keeps the highest scores in order. The lower number wins when two are equal.
fn offer(best: &mut Vec<(f64, usize)>, score: f64, text: usize) {
    let is_before = |other: &(f64, usize)| (-other.0, other.1) < (-score, text);
    if best.len() == TOP && is_before(&best[TOP - 1]) {
        return;
    }
    let place = best.partition_point(is_before);
    best.insert(place, (score, text));
    best.truncate(TOP);
}

fn split_words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .replace([',', '.'], "")
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

/// Low numbers give short words.
fn make_word(number: usize) -> String {
    let mut word = SYLLABLES[number % 10].to_string();
    let mut rest = number / 10;
    while rest > 0 {
        word += SYLLABLES[rest % 10];
        rest /= 10;
    }
    word
}

/// Few words are common and most are rare.
fn pick_word(words: usize, rng: &mut Rng) -> String {
    let chance = rng.next() % 100000;
    make_word(chance * chance / 100000 * chance / 100000 * words / 100000)
}

fn make_text(words: usize, rng: &mut Rng) -> String {
    let mut text = String::new();
    for sentence in 0..2 + rng.next() % 8 {
        if sentence > 0 {
            text += " ";
        }
        for i in 0..4 + rng.next() % 12 {
            let word = pick_word(words, rng);
            if i == 0 {
                text += &word[..1].to_uppercase();
                text += &word[1..];
            } else {
                text += if rng.next().is_multiple_of(8) {
                    ", "
                } else {
                    " "
                };
                text += &word;
            }
        }
        text += ".";
    }
    text
}

/// Takes a few words from a text.
fn make_question(text: &str, words: usize, rng: &mut Rng) -> String {
    let known = split_words(text);
    let mut parts: Vec<String> = (0..2 + rng.next() % 3)
        .map(|_| known[rng.next() % known.len()].clone())
        .collect();
    if rng.next().is_multiple_of(3) {
        parts.push(format!("-{}", pick_word(words, rng)));
    }
    parts.join(" ")
}

fn main() {
    let mut args = std::env::args().skip(1).map(|arg| arg.parse().unwrap());
    let count: usize = args.next().unwrap();
    let words: usize = args.next().unwrap();
    let question_count: usize = args.next().unwrap();
    let mut rng = Rng { state: 8501 };
    let texts: Vec<String> = (0..count).map(|_| make_text(words, &mut rng)).collect();
    let mut index = Index::default();
    for text in &texts {
        index.add(text);
    }
    let mut found = 0;
    let mut results = 0;
    let mut sum = 0.0;
    let mut checksum = 0;
    for _ in 0..question_count {
        let source = rng.next() % count;
        let best = index.search(&make_question(&texts[source], words, &mut rng));
        results += best.len();
        for (score, text) in best {
            sum += score;
            checksum = (checksum * 31 + text) % 1000000007;
            found += usize::from(text == source);
        }
    }
    println!(
        "bm25_search texts={count} words={} different={} questions={question_count} found={found} results={results} sum={sum:.4} checksum={checksum}",
        index.words,
        index.postings.len()
    );
}

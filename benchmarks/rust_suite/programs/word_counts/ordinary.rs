//! Counts the words of a long text, ignoring case and punctuation, and ranks them.
use std::cmp::Reverse;
use std::collections::HashMap;

const STARTS: [&str; 16] = [
    "b", "br", "c", "d", "f", "gl", "h", "k", "l", "m", "n", "p", "s", "st", "t", "w",
];
const MIDDLES: [&str; 8] = ["a", "e", "i", "o", "u", "ai", "ee", "ou"];

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn make_word(id: i64) -> String {
    let mut word = String::new();
    let mut left = id as usize;
    loop {
        word += STARTS[left % 16];
        word += MIDDLES[left / 16 % 8];
        left /= 128;
        if left == 0 {
            return word;
        }
    }
}

/// Common words have low numbers, so the text repeats them a lot.
fn make_text(count: usize, rng: &mut Rng) -> String {
    let mut lines = Vec::new();
    let mut line: Vec<String> = Vec::new();
    for _ in 0..count {
        let id = rng.next();
        let word = make_word(id % (1 + rng.next() % 20000));
        match rng.next() % 12 {
            0 => line.push(word.to_uppercase()),
            1 => line.push(word + ","),
            2 => line.push(format!("({word})")),
            3 => {
                line.push(word + ".");
                lines.push(line.join(" "));
                line.clear();
            }
            _ => line.push(word),
        }
    }
    lines.push(line.join(" "));
    lines.join("\n")
}

fn bare(word: &str) -> String {
    let text = word.to_lowercase();
    let mut text = text.as_str();
    for mark in [",", ".", ")"] {
        text = text.strip_suffix(mark).unwrap_or(text);
    }
    text.strip_prefix("(").unwrap_or(text).to_string()
}

fn main() {
    let words: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 131 };
    let text = make_text(words, &mut rng);
    let mut counts: HashMap<String, i64> = HashMap::new();
    for line in text.lines() {
        for part in line.split_whitespace() {
            *counts.entry(bare(part)).or_insert(0) += 1;
        }
    }
    let mut ranking: Vec<(String, i64)> = counts.into_iter().collect();
    // By count, and by word where counts are equal.
    ranking.sort();
    ranking.sort_by_key(|(_, count)| Reverse(*count));
    let top: Vec<String> = ranking
        .iter()
        .take(5)
        .map(|(word, count)| format!("{word}:{count}"))
        .collect();
    let once = ranking.iter().filter(|(_, count)| *count == 1).count();
    println!(
        "word_counts words={words} bytes={} different={} once={once} top={}",
        text.len(),
        ranking.len(),
        top.join(",")
    );
}

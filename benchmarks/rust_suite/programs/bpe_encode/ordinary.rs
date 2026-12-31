//! Turns text into token ids with byte-pair encoding, as GPT-style tokenizers do.
//!
//! It learns a small set of merges from a word list first, so that no vocabulary
//! file is needed. Only the encoding is timed as work.
use std::collections::HashMap;
use std::time::Instant;

const MERGES: i64 = 1000;
const STARTS: [&str; 16] = [
    "b", "br", "c", "d", "f", "gl", "h", "k", "l", "m", "n", "p", "s", "st", "t", "w",
];
const MIDDLES: [&str; 8] = ["a", "e", "i", "o", "u", "ai", "ee", "ou"];
const ENDS: [&str; 8] = ["", "n", "r", "s", "ng", "ck", "ly", "tion"];

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn make_word(rng: &mut Rng) -> String {
    let mut word = String::new();
    for _ in 0..1 + rng.next() % 3 {
        let r = rng.next() as usize;
        word += STARTS[r % 16];
        word += MIDDLES[r / 16 % 8];
    }
    word + ENDS[rng.next() as usize % 8]
}

/// Words are separated by one space or a line end. Some end in punctuation, and
/// some are numbers.
fn make_text(count: usize, words: &[String], rng: &mut Rng) -> String {
    let mut text = String::new();
    for i in 0..count {
        let style = rng.next() % 40;
        if i > 0 {
            text.push(if style == 0 { '\n' } else { ' ' });
        }
        if style == 1 {
            text += &(rng.next() % 100000).to_string();
        } else if style == 2 {
            text += &make_word(rng);
        } else {
            // Common words have low numbers.
            let id = rng.next();
            text += &words[(id % (1 + rng.next() % words.len() as i64)) as usize];
        }
        if style == 3 || style == 4 {
            text.push(',');
        } else if style == 5 {
            text += "...";
        }
    }
    text
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Pair {
    left: i64,
    right: i64,
}

struct Tokenizer {
    ranks: HashMap<Pair, i64>,
}

impl Tokenizer {
    /// Merges the best pair again and again until no pair is known.
    fn encode_piece(&self, piece: &[u8], out: &mut Vec<i64>) {
        let mut symbols: Vec<i64> = piece.iter().map(|&byte| byte as i64).collect();
        while symbols.len() > 1 {
            let best = symbols
                .windows(2)
                .filter_map(|pair| self.rank(pair[0], pair[1]))
                .min();
            match best {
                Some(rank) => symbols = self.merged(&symbols, rank),
                None => break,
            }
        }
        out.extend(symbols);
    }

    fn rank(&self, left: i64, right: i64) -> Option<i64> {
        self.ranks.get(&Pair { left, right }).copied()
    }

    fn merged(&self, symbols: &[i64], rank: i64) -> Vec<i64> {
        let mut result = Vec::new();
        let mut i = 0;
        while i < symbols.len() {
            if i + 1 < symbols.len() && self.rank(symbols[i], symbols[i + 1]) == Some(rank) {
                result.push(256 + rank);
                i += 2;
            } else {
                result.push(symbols[i]);
                i += 1;
            }
        }
        result
    }

    fn encode(&self, text: &[u8]) -> Vec<i64> {
        let mut out = Vec::new();
        let mut start = 0;
        while start < text.len() {
            let end = piece_end(text, start);
            self.encode_piece(&text[start..end], &mut out);
            start = end;
        }
        out
    }
}

fn kind(byte: u8) -> i64 {
    match byte {
        b'a'..=b'z' => 0,
        b'0'..=b'9' => 1,
        b' ' | b'\n' => 2,
        _ => 3,
    }
}

/// A piece is a run of letters, digits or punctuation, with the space before it.
fn piece_end(text: &[u8], start: usize) -> usize {
    if text[start] == b'\n' {
        return start + 1;
    }
    let mut at = start;
    if text[at] == b' ' {
        at += 1;
    }
    let wanted = kind(text[at]);
    while at < text.len() && kind(text[at]) == wanted {
        at += 1;
    }
    at
}

/// Learns merges by counting every pair again after each merge.
fn learn(words: &[String]) -> Tokenizer {
    let mut tokenizer = Tokenizer {
        ranks: HashMap::new(),
    };
    let mut pieces: Vec<Vec<i64>> = words
        .iter()
        .map(|word| {
            std::iter::once(32)
                .chain(word.bytes().map(|byte| byte as i64))
                .collect()
        })
        .collect();
    for rank in 0..MERGES {
        let mut counts: HashMap<Pair, i64> = HashMap::new();
        for piece in &pieces {
            for pair in piece.windows(2) {
                *counts
                    .entry(Pair {
                        left: pair[0],
                        right: pair[1],
                    })
                    .or_insert(0) += 1;
            }
        }
        let best = counts
            .iter()
            .max_by_key(|(pair, count)| (**count, std::cmp::Reverse(**pair)))
            .map_or(Pair { left: 0, right: 0 }, |(pair, _)| *pair);
        tokenizer.ranks.insert(best, rank);
        for piece in &mut pieces {
            *piece = tokenizer.merged(piece, rank);
        }
    }
    tokenizer
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 211 };
    let words: Vec<String> = (0..400).map(|_| make_word(&mut rng)).collect();
    let tokenizer = learn(&words);
    let text = make_text(count, &words, &mut rng);
    let started = Instant::now();
    let ids = tokenizer.encode(text.as_bytes());
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let checksum = ids.iter().fold(0, |sum, id| (sum * 31 + id) % 1000000007);
    println!(
        "bpe_encode words={count} bytes={} tokens={} checksum={checksum}",
        text.len(),
        ids.len()
    );
}

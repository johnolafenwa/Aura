//! Makes words and learns a vocabulary from them.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use crate::random::Random;

const STARTS: [&str; 20] = [
    "b", "br", "c", "d", "f", "gr", "h", "k", "l", "m", "n", "p", "qu", "r", "s", "st", "t", "tr",
    "v", "w",
];
const MIDDLES: [&str; 10] = ["a", "e", "i", "o", "u", "ai", "ea", "é", "ou", "ü"];
const ENDS: [&str; 10] = ["", "n", "r", "s", "ng", "ck", "ly", "tion", "日", "ment"];
pub const WORDS: usize = 300;

/// The words with their counts.
pub fn make_words(seed: u64) -> Vec<(String, u64)> {
    let mut random = Random::new(seed);
    (0..WORDS)
        .map(|_| {
            let mut word = String::new();
            for _ in 0..random.below(3) + 1 {
                let number = random.next() as usize;
                word += STARTS[number % 20];
                word += MIDDLES[number / 20 % 10];
            }
            word += ENDS[random.below(10)];
            (word, random.next() % 50 + 1)
        })
        .collect()
}

/// Learns up to `ranks` tokens, the single bytes first.
pub fn learn(ranks: usize, seed: u64) -> Vec<Vec<u8>> {
    let mut pieces: Vec<(Vec<u32>, u64)> = make_words(seed)
        .into_iter()
        .map(|(word, count)| {
            let piece = std::iter::once(b' ').chain(word.bytes()).map(u32::from);
            (piece.collect(), count)
        })
        .collect();
    let mut tokens: Vec<Vec<u8>> = (0..=255).map(|byte| vec![byte]).collect();
    let mut known: HashSet<Vec<u8>> = tokens.iter().cloned().collect();
    while tokens.len() < ranks {
        let mut counts: HashMap<(u32, u32), u64> = HashMap::new();
        for (piece, count) in &pieces {
            for pair in piece.windows(2) {
                *counts.entry((pair[0], pair[1])).or_default() += count;
            }
        }
        let join = |(left, right): (u32, u32)| {
            [&tokens[left as usize][..], &tokens[right as usize]].concat()
        };
        let best = counts
            .into_iter()
            .filter(|&(pair, _)| !known.contains(&join(pair)))
            .max_by_key(|&(pair, count)| (count, Reverse(pair)));
        let Some((pair, _)) = best else { break };
        let joined = join(pair);
        for (piece, _) in &mut pieces {
            replace(piece, pair, tokens.len() as u32);
        }
        known.insert(joined.clone());
        tokens.push(joined);
    }
    tokens
}

/// Puts `token` for each `pair`, from left to right.
fn replace(piece: &mut Vec<u32>, pair: (u32, u32), token: u32) {
    let mut kept = 0;
    let mut at = 0;
    while at < piece.len() {
        if piece[at] == pair.0 && piece.get(at + 1) == Some(&pair.1) {
            piece[kept] = token;
            at += 2;
        } else {
            piece[kept] = piece[at];
            at += 1;
        }
        kept += 1;
    }
    piece.truncate(kept);
}

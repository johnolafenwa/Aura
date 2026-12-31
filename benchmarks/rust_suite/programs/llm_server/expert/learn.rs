//! Makes words and learns a vocabulary from them.

use hashbrown::{HashMap, HashSet};
use multiversion::multiversion;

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

/// A pair of neighbours, and the pieces where it was seen. Some of them may have lost it.
struct Pair {
    left: u32,
    right: u32,
    pieces: Vec<u32>,
    /// If its joined bytes are a token already.
    known: bool,
}

/// The counts of all pairs, kept up to date while pieces change.
#[derive(Default)]
struct Pairs {
    places: HashMap<u64, u32>,
    pairs: Vec<Pair>,
    /// For each pair its count, then its tokens turned round, so that the best
    /// pair has the largest number. Zero for a pair that is known.
    keys: Vec<u64>,
}

/// Tokens are below 2^17, so this many bits hold a pair.
const PAIR_BITS: u32 = 34;

impl Pairs {
    /// Adds the count of a piece to its pairs, or takes it away.
    fn count(&mut self, piece: u32, symbols: &[u32], count: u64, add: bool) {
        for symbols in symbols.windows(2) {
            let (left, right) = (symbols[0], symbols[1]);
            let packed = u64::from(left) << (PAIR_BITS / 2) | u64::from(right);
            let place = *self.places.entry(packed).or_insert_with(|| {
                self.pairs.push(Pair {
                    left,
                    right,
                    pieces: Vec::new(),
                    known: false,
                });
                self.keys.push((1 << PAIR_BITS) - 1 - packed);
                self.keys.len() as u32 - 1
            });
            let pair = &mut self.pairs[place as usize];
            if add && pair.pieces.last() != Some(&piece) {
                pair.pieces.push(piece);
            }
            if !pair.known {
                let change = count << PAIR_BITS;
                let key = &mut self.keys[place as usize];
                *key = if add { *key + change } else { *key - change };
            }
        }
    }
}

#[multiversion(targets("x86_64+avx512f", "x86_64+avx2"))]
fn largest(keys: &[u64]) -> u64 {
    keys.iter().fold(0, |best, &key| best.max(key))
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
    let mut pairs = Pairs::default();
    for (number, (symbols, count)) in pieces.iter().enumerate() {
        pairs.count(number as u32, symbols, *count, true);
    }
    let mut tokens: Vec<Vec<u8>> = (0..=255).map(|byte| vec![byte]).collect();
    let mut known: HashSet<Vec<u8>> = tokens.iter().cloned().collect();
    while tokens.len() < ranks {
        let key = largest(&pairs.keys);
        if key >> PAIR_BITS == 0 {
            break;
        }
        let place = pairs
            .keys
            .iter()
            .position(|&other| other == key)
            .expect("the key is there");
        let pair = &mut pairs.pairs[place];
        let (left, right) = (pair.left, pair.right);
        pair.known = true;
        pairs.keys[place] = 0;
        let joined = [&tokens[left as usize][..], &tokens[right as usize]].concat();
        if !known.insert(joined.clone()) {
            continue;
        }
        for number in std::mem::take(&mut pair.pieces) {
            let (symbols, count) = &mut pieces[number as usize];
            pairs.count(number, symbols, *count, false);
            replace(symbols, (left, right), tokens.len() as u32);
            pairs.count(number, symbols, *count, true);
        }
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

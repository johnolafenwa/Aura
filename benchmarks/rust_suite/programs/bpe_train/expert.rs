//! Learns the merges of a byte-pair tokenizer from a text, as GPT-style tokenizers are trained.
//!
//! All symbols sit in one flat list. Each pair has a number, and its count and its places
//! are kept in lists by that number, so a merge does one hash lookup for each new neighbour.
use hashbrown::HashMap;
use std::collections::BinaryHeap;

const STARTS: [&str; 16] = [
    "b", "br", "c", "d", "f", "gl", "h", "k", "l", "m", "n", "p", "s", "st", "t", "w",
];
const MIDDLES: [&str; 8] = ["a", "e", "i", "o", "u", "ai", "ee", "ou"];
const ENDS: [&str; 8] = ["", "n", "r", "s", "ng", "ck", "ly", "tion"];
/// Ends a word, and fills the place of a symbol that was joined to the one before it.
const GAP: u32 = u32::MAX;

struct Rng {
    state: usize,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn make_text(count: usize, rng: &mut Rng) -> String {
    let mut pool = String::new();
    let mut ends = vec![0];
    for _ in 0..count / 8 + 1 {
        for _ in 0..1 + rng.next() % 4 {
            let r = rng.next();
            pool += STARTS[r % 16];
            pool += MIDDLES[r / 16 % 8];
        }
        pool += ENDS[rng.next() % 8];
        ends.push(pool.len());
    }
    let mut text = String::with_capacity(count * 10);
    for i in 0..count {
        if i > 0 {
            text.push(' ');
        }
        let id = rng.next();
        let word = id % (1 + rng.next() % (ends.len() - 1));
        text += &pool[ends[word]..ends[word + 1]];
    }
    text
}

fn key(left: u32, right: u32) -> u64 {
    (left as u64) << 32 | right as u64
}

/// Orders candidates by count, and by the smaller pair where counts are equal.
fn rank(count: i64, pair: u64) -> u128 {
    (count as u128) << 64 | !pair as u128
}

#[derive(Default)]
struct Pairs {
    numbers: HashMap<u64, u32>,
    keys: Vec<u64>,
    counts: Vec<i64>,
    places: Vec<Vec<u32>>,
}

impl Pairs {
    fn number(&mut self, left: u32, right: u32) -> usize {
        let pair = key(left, right);
        *self.numbers.entry(pair).or_insert_with(|| {
            self.keys.push(pair);
            self.counts.push(0);
            self.places.push(Vec::new());
            self.keys.len() as u32 - 1
        }) as usize
    }
}

struct Trainer {
    symbols: Vec<u32>,
    /// How many places the symbol at each place covers. Only the first is kept right.
    widths: Vec<u32>,
    /// The place before the symbol that starts at each place.
    before: Vec<u32>,
    times: Vec<u32>,
    pairs: Pairs,
}

impl Trainer {
    fn new(counts: &HashMap<&[u8], u32>) -> Trainer {
        let mut trainer = Trainer {
            symbols: vec![GAP],
            widths: vec![1],
            before: vec![0],
            times: vec![0],
            pairs: Pairs::default(),
        };
        for (word, &count) in counts {
            for &byte in *word {
                let at = trainer.symbols.len() as u32;
                trainer.symbols.push(byte as u32);
                trainer.before.push(at - 1);
                trainer.times.push(count);
                if trainer.symbols[at as usize - 1] != GAP {
                    let left = trainer.symbols[at as usize - 1];
                    let pair = trainer.pairs.number(left, byte as u32);
                    trainer.pairs.counts[pair] += count as i64;
                    trainer.pairs.places[pair].push(at - 1);
                }
            }
            trainer.before.push(trainer.symbols.len() as u32 - 1);
            trainer.symbols.push(GAP);
            trainer.times.push(0);
        }
        trainer.widths = vec![1; trainer.symbols.len()];
        trainer
    }

    fn change(&mut self, left: u32, right: u32, count: i64, place: usize, touched: &mut Vec<u32>) {
        let pair = self.pairs.number(left, right);
        self.pairs.counts[pair] += count;
        if count > 0 {
            if self.pairs.places[pair].is_empty() {
                touched.push(pair as u32);
            }
            self.pairs.places[pair].push(place as u32);
        }
    }

    fn merge(&mut self, pair: usize, joined: u32, touched: &mut Vec<u32>) {
        let (left, right) = (
            (self.pairs.keys[pair] >> 32) as u32,
            self.pairs.keys[pair] as u32,
        );
        let mut places = std::mem::take(&mut self.pairs.places[pair]);
        if left == right {
            // Runs such as "aaa" must be joined from the left.
            places.sort_unstable();
        }
        for at in places {
            let at = at as usize;
            let second = at + self.widths[at] as usize;
            if self.symbols[at] != left || self.symbols.get(second) != Some(&right) {
                continue;
            }
            let after = second + self.widths[second] as usize;
            let before = self.before[at] as usize;
            let count = self.times[at] as i64;
            self.symbols[at] = joined;
            self.symbols[second] = GAP;
            self.widths[at] = (after - at) as u32;
            self.before[after] = at as u32;
            if self.symbols[before] != GAP {
                let symbol = self.symbols[before];
                self.change(symbol, left, -count, before, touched);
                self.change(symbol, joined, count, before, touched);
            }
            if self.symbols[after] != GAP {
                let symbol = self.symbols[after];
                self.change(right, symbol, -count, at, touched);
                self.change(joined, symbol, count, at, touched);
            }
        }
        self.pairs.counts[pair] = 0;
    }

    fn learn(&mut self, merges: usize) -> Vec<(u64, i64)> {
        let mut queue: BinaryHeap<(u128, u32)> = (0..self.pairs.keys.len())
            .map(|pair| {
                (
                    rank(self.pairs.counts[pair], self.pairs.keys[pair]),
                    pair as u32,
                )
            })
            .collect();
        let mut learned = Vec::with_capacity(merges);
        let mut touched = Vec::new();
        while learned.len() < merges {
            let Some((queued, pair)) = queue.pop() else {
                break;
            };
            let pair = pair as usize;
            let count = self.pairs.counts[pair];
            if (queued >> 64) as i64 != count {
                if count > 0 {
                    queue.push((rank(count, self.pairs.keys[pair]), pair as u32));
                }
                continue;
            }
            if count == 0 {
                break;
            }
            let joined = 256 + learned.len() as u32;
            learned.push((self.pairs.keys[pair], count));
            self.merge(pair, joined, &mut touched);
            for pair in touched.drain(..) {
                let count = self.pairs.counts[pair as usize];
                queue.push((rank(count, self.pairs.keys[pair as usize]), pair));
            }
        }
        learned
    }
}

fn longest_token(learned: &[(u64, i64)]) -> String {
    let mut lengths = vec![1u32; 256];
    let mut longest = 0;
    for (pair, _) in learned {
        let length = lengths[(pair >> 32) as usize] + lengths[*pair as u32 as usize];
        if length > lengths[longest] {
            longest = lengths.len();
        }
        lengths.push(length);
    }
    let (mut text, mut open) = (String::new(), vec![longest]);
    while let Some(symbol) = open.pop() {
        if symbol < 256 {
            text.push(symbol as u8 as char);
        } else {
            let pair = learned[symbol - 256].0;
            open.push(pair as u32 as usize);
            open.push((pair >> 32) as usize);
        }
    }
    text
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let count = args[1].parse().unwrap();
    let mut rng = Rng { state: 307 };
    let text = make_text(count, &mut rng);
    let mut counts: HashMap<&[u8], u32> = HashMap::new();
    let mut start = 0;
    for end in memchr::memchr_iter(b' ', text.as_bytes()).chain([text.len()]) {
        *counts.entry(&text.as_bytes()[start..end]).or_insert(0) += 1;
        start = end + 1;
    }
    let mut trainer = Trainer::new(&counts);
    let learned = trainer.learn(args[2].parse().unwrap());
    let mut checksum = 0;
    for (pair, count) in &learned {
        for value in [pair >> 32, *pair as u32 as u64, *count as u64] {
            checksum = (checksum * 31 + value) % 1000000007;
        }
    }
    let tokens: u64 = (trainer.symbols.iter().zip(&trainer.times))
        .filter(|(symbol, _)| **symbol != GAP)
        .map(|(_, times)| *times as u64)
        .sum();
    println!(
        "bpe_train words={count} different={} merges={} tokens={tokens} longest={} checksum={checksum}",
        counts.len(),
        learned.len(),
        longest_token(&learned)
    );
}

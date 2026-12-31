//! Learns a byte-pair vocabulary from the pre-tokens of a corpus.

use crate::pretokenize::pretokens;
use crate::specials::{split, Part};
use crate::vocabulary::{Id, Pair};
use std::cmp::Reverse;
use std::collections::hash_map::Entry;
use std::collections::{BinaryHeap, HashMap, HashSet};

pub const MAX_VOCAB: usize = 32_768;

pub struct TrainOptions {
    pub vocab: usize,
    pub min_frequency: u64,
    pub special: Vec<String>,
}

impl Default for TrainOptions {
    fn default() -> Self {
        TrainOptions {
            vocab: 1000,
            min_frequency: 2,
            special: vec!["<|endoftext|>".to_string()],
        }
    }
}

/// What training learned. Token ids start with the special tokens.
pub struct Trained {
    pub special: Vec<String>,
    pub tokens: Vec<Vec<u8>>,
    pub merges: Vec<Pair>,
    pub words: u64,
    pub distinct: usize,
}

impl Trained {
    pub fn longest(&self) -> usize {
        let plain = &self.tokens[self.special.len()..];
        plain.iter().map(Vec::len).max().unwrap_or(0)
    }
}

/// A distinct pre-token as its current token ids, and how often it occurs.
struct Word {
    symbols: Vec<Id>,
    count: u64,
}

/// The pairs with their counts. The heap may hold old counts, which are
/// noticed when they come out.
struct Pairs {
    min_frequency: u64,
    counts: HashMap<Pair, u64>,
    /// The words that hold each pair, or held it once.
    words: HashMap<Pair, Vec<usize>>,
    heap: BinaryHeap<(u64, Reverse<Pair>)>,
    chosen: HashSet<Pair>,
}

impl Pairs {
    fn new(words: &[Word], min_frequency: u64) -> Self {
        let mut pairs = Pairs {
            min_frequency,
            counts: HashMap::new(),
            words: HashMap::new(),
            heap: BinaryHeap::new(),
            chosen: HashSet::new(),
        };
        for (index, word) in words.iter().enumerate() {
            for pair in neighbours(&word.symbols) {
                *pairs.counts.entry(pair).or_default() += word.count;
                pairs.words.entry(pair).or_default().push(index);
            }
        }
        let counts = std::mem::take(&mut pairs.counts);
        for (&pair, &count) in &counts {
            pairs.offer(pair, count);
        }
        pairs.counts = counts;
        pairs
    }

    fn offer(&mut self, pair: Pair, count: u64) {
        if count >= self.min_frequency && !self.chosen.contains(&pair) {
            self.heap.push((count, Reverse(pair)));
        }
    }

    /// Takes the most frequent pair that has not been chosen before.
    fn choose(&mut self) -> Option<Pair> {
        while let Some((count, Reverse(pair))) = self.heap.pop() {
            if self.chosen.contains(&pair) {
                continue;
            }
            let current = self.counts.get(&pair).copied().unwrap_or(0);
            if current == count {
                self.chosen.insert(pair);
                return Some(pair);
            }
            if current < count {
                self.offer(pair, current);
            }
        }
        None
    }

    /// Replaces `pair` by `token` in every word that holds it.
    fn merge(&mut self, words: &mut [Word], pair: Pair, token: Id) {
        let mut raised = HashSet::new();
        for index in self.words.remove(&pair).unwrap_or_default() {
            let Word { symbols, count } = &mut words[index];
            if !neighbours(symbols).any(|held| held == pair) {
                continue;
            }
            for old in neighbours(symbols) {
                if let Entry::Occupied(mut entry) = self.counts.entry(old) {
                    *entry.get_mut() -= *count;
                    if *entry.get() == 0 {
                        entry.remove();
                    }
                }
            }
            merge_symbols(symbols, pair, token);
            for new in neighbours(symbols) {
                *self.counts.entry(new).or_default() += *count;
                if new.0 == token || new.1 == token {
                    self.words.entry(new).or_default().push(index);
                    raised.insert(new);
                }
            }
        }
        for pair in raised {
            let count = self.counts.get(&pair).copied().unwrap_or(0);
            self.offer(pair, count);
        }
    }
}

fn neighbours(symbols: &[Id]) -> impl Iterator<Item = Pair> + '_ {
    symbols.windows(2).map(|pair| (pair[0], pair[1]))
}

/// Replaces each place of `pair`, from the left, by `token`.
fn merge_symbols(symbols: &mut Vec<Id>, pair: Pair, token: Id) {
    let mut kept = 0;
    let mut at = 0;
    while at < symbols.len() {
        if at + 1 < symbols.len() && (symbols[at], symbols[at + 1]) == pair {
            symbols[kept] = token;
            at += 2;
        } else {
            symbols[kept] = symbols[at];
            at += 1;
        }
        kept += 1;
    }
    symbols.truncate(kept);
}

fn count_words<'a>(texts: &'a [String], special: &[String]) -> HashMap<&'a str, u64> {
    let mut counts = HashMap::new();
    for text in texts {
        for part in split(text, special) {
            if let Part::Text(part) = part {
                for word in pretokens(part) {
                    *counts.entry(word).or_default() += 1;
                }
            }
        }
    }
    counts
}

pub fn train(texts: &[String], options: &TrainOptions) -> Trained {
    let counts = count_words(texts, &options.special);
    let first_byte = options.special.len() as Id;
    let mut words: Vec<Word> = counts
        .iter()
        .map(|(word, &count)| Word {
            symbols: word
                .bytes()
                .map(|byte| first_byte + Id::from(byte))
                .collect(),
            count,
        })
        .collect();

    let mut tokens: Vec<Vec<u8>> = options
        .special
        .iter()
        .map(|name| name.clone().into_bytes())
        .chain((0..=255).map(|byte| vec![byte]))
        .collect();
    let mut ids: HashMap<Vec<u8>, Id> = tokens
        .iter()
        .enumerate()
        .map(|(id, token)| (token.clone(), id as Id))
        .collect();
    let mut merges = Vec::new();
    let mut pairs = Pairs::new(&words, options.min_frequency);
    while tokens.len() < options.vocab {
        let Some(pair) = pairs.choose() else {
            break;
        };
        let bytes = [&tokens[pair.0 as usize][..], &tokens[pair.1 as usize]].concat();
        let token = *ids.entry(bytes).or_insert_with_key(|bytes| {
            tokens.push(bytes.clone());
            (tokens.len() - 1) as Id
        });
        merges.push(pair);
        pairs.merge(&mut words, pair, token);
    }
    Trained {
        special: options.special.clone(),
        tokens,
        merges,
        words: counts.values().sum(),
        distinct: counts.len(),
    }
}

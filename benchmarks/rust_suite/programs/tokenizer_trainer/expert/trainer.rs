//! Learns a byte-pair vocabulary from the pre-tokens of a corpus.
//!
//! The words' symbols live in one flat buffer. Pair counts are kept up to date
//! by looking only at the places where a merge happens, and a heap whose
//! entries may be out of date gives the best pair.

use crate::pairmap::PairMap;
use crate::parallel::{map_with, ranges};
use crate::pretokenize::{for_each_pretoken, Starts};
use crate::specials::{split, Part};
use crate::vocabulary::{Id, Pair};
use crate::words::WordTable;
use hashbrown::HashMap;
use std::collections::BinaryHeap;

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

/// How many texts one thread counts at a time.
const COUNT_TEXTS: usize = 512;

/// A token as the words hold it. `MAX_VOCAB` tokens fit.
type Symbol = u16;

fn count_words<'a>(texts: &[&'a str], special: &[String]) -> (WordTable<'a, u64>, u64) {
    let parts = ranges(texts.len(), COUNT_TEXTS);
    let init = || (WordTable::new(), Starts::default());
    let (totals, states) = map_with(&parts, init, |(table, starts), range| {
        let mut total = 0;
        for text in &texts[range.clone()] {
            for part in split(text, special) {
                if let Part::Text(part) = part {
                    for_each_pretoken(part.as_bytes(), starts, |rest, length| {
                        *table.get_or_insert(rest, length, || 0) += 1;
                        total += 1;
                    });
                }
            }
        }
        total
    });
    let mut tables: Vec<_> = states.into_iter().map(|(table, _)| table).collect();
    tables.sort_by_key(WordTable::len);
    let mut all = tables.pop().unwrap_or_else(WordTable::new);
    for table in tables {
        all.add(table);
    }
    (all, totals.iter().sum())
}

/// A distinct word: its symbols are `length` ones from `start`.
struct Word {
    start: usize,
    length: u32,
    count: u64,
}

/// What is known of a pair. Its place in the list of pairs names it.
struct PairState {
    pair: (Symbol, Symbol),
    chosen: bool,
    count: u64,
    /// The words that hold the pair, or held it once.
    words: Vec<u32>,
}

/// The pairs that a neighbour of the current merge is in, on one side of it:
/// the one it was in, and the one with the new token.
#[derive(Clone, Copy, Default)]
struct Neighbour {
    /// The merge that set the others.
    stamp: u32,
    old: u32,
    new: u32,
}

/// A pair's count when it was put in the heap, then the pair so that the
/// smallest comes first, then the place of its state, all in one number.
type Candidate = u128;

struct Learner {
    min_frequency: u64,
    symbols: Vec<Symbol>,
    words: Vec<Word>,
    pairs: Vec<PairState>,
    places: PairMap<u32>,
    heap: BinaryHeap<Candidate>,
    /// By token: the neighbours before and after the places that change.
    before: Vec<Neighbour>,
    after: Vec<Neighbour>,
}

/// The place of a pair's state, which is made when the pair is new.
fn state_of(pairs: &mut Vec<PairState>, places: &mut PairMap<u32>, pair: (Symbol, Symbol)) -> u32 {
    let key = (u64::from(pair.0) << 16) | u64::from(pair.1);
    *places.entry(key).or_insert_with(|| {
        pairs.push(PairState {
            pair,
            chosen: false,
            count: 0,
            words: Vec::new(),
        });
        pairs.len() as u32 - 1
    })
}

impl PairState {
    fn add(&mut self, word: u32, count: u64) {
        self.count += count;
        if self.words.last() != Some(&word) {
            self.words.push(word);
        }
    }

    fn candidate(&self, place: u32) -> Candidate {
        let order = !((u32::from(self.pair.0) << 16) | u32::from(self.pair.1));
        (u128::from(self.count) << 64) | (u128::from(order) << 32) | u128::from(place)
    }
}

impl Learner {
    fn new(counts: &WordTable<u64>, first_byte: Symbol, options: &TrainOptions) -> Self {
        let mut symbols = Vec::new();
        let mut words = Vec::with_capacity(counts.len());
        counts.for_each(|word, count| {
            words.push(Word {
                start: symbols.len(),
                length: word.len() as u32,
                count,
            });
            symbols.extend(word.iter().map(|&byte| first_byte + Symbol::from(byte)));
        });

        let mut pairs = Vec::new();
        let mut places = PairMap::default();
        // The first pairs are of bytes, so a table finds them.
        let mut known = vec![u32::MAX; 256 * 256];
        for (index, word) in words.iter().enumerate() {
            for pair in symbols[word.start..][..word.length as usize].windows(2) {
                let (left, right) = (pair[0] - first_byte, pair[1] - first_byte);
                let place = &mut known[usize::from(left) << 8 | usize::from(right)];
                if *place == u32::MAX {
                    *place = state_of(&mut pairs, &mut places, (pair[0], pair[1]));
                }
                pairs[*place as usize].add(index as u32, word.count);
            }
        }
        let heap = pairs
            .iter()
            .enumerate()
            .filter(|(_, state)| state.count >= options.min_frequency)
            .map(|(place, state)| state.candidate(place as u32))
            .collect();
        Learner {
            min_frequency: options.min_frequency,
            symbols,
            words,
            pairs,
            places,
            heap,
            before: vec![Neighbour::default(); options.vocab],
            after: vec![Neighbour::default(); options.vocab],
        }
    }

    fn offer(&mut self, place: u32) {
        let state = &self.pairs[place as usize];
        if state.count >= self.min_frequency && !state.chosen {
            self.heap.push(state.candidate(place));
        }
    }

    /// Takes the most frequent pair that has not been chosen before.
    fn choose(&mut self) -> Option<u32> {
        while let Some(candidate) = self.heap.pop() {
            let place = candidate as u32;
            let state = &mut self.pairs[place as usize];
            let count = (candidate >> 64) as u64;
            if state.count == count && !state.chosen {
                state.chosen = true;
                return Some(place);
            }
            if state.count < count {
                self.offer(place);
            }
        }
        None
    }

    /// Replaces the pair at `place` by `token` in every word. `stamp` is
    /// another number for each merge, and not 0.
    fn merge(&mut self, place: u32, token: Symbol, stamp: u32) {
        let Learner {
            symbols,
            words,
            pairs,
            places,
            before,
            after,
            ..
        } = self;
        let (left, right) = pairs[place as usize].pair;
        let mut raised = Vec::new();
        for index in std::mem::take(&mut pairs[place as usize].words) {
            let word = &mut words[index as usize];
            let symbols = &mut symbols[word.start..][..word.length as usize];
            let Some(first) = symbols.windows(2).position(|pair| pair == [left, right]) else {
                continue;
            };
            let count = word.count;
            let (mut kept, mut at) = (first, first);
            while at < symbols.len() {
                if symbols[at] != left || symbols.get(at + 1) != Some(&right) {
                    symbols[kept] = symbols[at];
                    kept += 1;
                    at += 1;
                    continue;
                }
                pairs[place as usize].count -= count;
                if kept > 0 {
                    let symbol = symbols[kept - 1];
                    let side = &mut before[usize::from(symbol)];
                    if side.stamp != stamp {
                        side.stamp = stamp;
                        side.old = state_of(pairs, places, (symbol, left));
                        side.new = state_of(pairs, places, (symbol, token));
                        raised.push(side.new);
                    }
                    pairs[side.old as usize].count -= count;
                    pairs[side.new as usize].add(index, count);
                }
                if let Some(&symbol) = symbols.get(at + 2) {
                    let side = &mut after[usize::from(symbol)];
                    if side.stamp != stamp {
                        side.stamp = stamp;
                        side.old = state_of(pairs, places, (right, symbol));
                        side.new = state_of(pairs, places, (token, symbol));
                        raised.push(side.new);
                    }
                    pairs[side.old as usize].count -= count;
                    pairs[side.new as usize].add(index, count);
                }
                symbols[kept] = token;
                kept += 1;
                at += 2;
            }
            word.length = kept as u32;
        }
        for place in raised {
            self.offer(place);
        }
    }
}

pub fn train(texts: &[&str], options: &TrainOptions) -> Trained {
    let (counts, words) = count_words(texts, &options.special);
    let mut tokens: Vec<Vec<u8>> = options
        .special
        .iter()
        .map(|name| name.clone().into_bytes())
        .chain((0..=255).map(|byte| vec![byte]))
        .collect();
    let mut ids: HashMap<Vec<u8>, Symbol> = tokens
        .iter()
        .zip(0..)
        .map(|(token, id)| (token.clone(), id))
        .collect();
    let mut merges = Vec::new();
    let mut learner = Learner::new(&counts, options.special.len() as Symbol, options);
    while tokens.len() < options.vocab {
        let Some(place) = learner.choose() else {
            break;
        };
        let (left, right) = learner.pairs[place as usize].pair;
        let bytes = [&tokens[usize::from(left)][..], &tokens[usize::from(right)]].concat();
        let token = *ids.entry(bytes).or_insert_with_key(|bytes| {
            tokens.push(bytes.clone());
            (tokens.len() - 1) as Symbol
        });
        merges.push((Id::from(left), Id::from(right)));
        learner.merge(place, token, merges.len() as u32);
    }
    Trained {
        special: options.special.clone(),
        tokens,
        merges,
        words,
        distinct: counts.len(),
    }
}

//! Turns text into token ids.

use crate::pretokenize::pretokens;
use crate::specials::{split, Part};
use crate::vocabulary::{Id, Vocabulary};
use std::collections::HashMap;

/// Encodes texts and remembers the ids of the words it has met.
pub struct Encoder<'v> {
    vocabulary: &'v Vocabulary,
    names: Vec<&'v str>,
    cache: HashMap<String, Vec<Id>>,
    /// Pre-tokens met so far, and those of them that became one token.
    pub words: u64,
    pub single: u64,
}

impl<'v> Encoder<'v> {
    pub fn new(vocabulary: &'v Vocabulary) -> Self {
        Encoder {
            vocabulary,
            names: vocabulary
                .specials
                .iter()
                .map(|(name, _)| name.as_str())
                .collect(),
            cache: HashMap::new(),
            words: 0,
            single: 0,
        }
    }

    pub fn encode(&mut self, text: &str) -> Vec<Id> {
        let mut ids = Vec::new();
        for part in split(text, &self.names) {
            match part {
                Part::Special(index) => ids.push(self.vocabulary.specials[index].1),
                Part::Text(part) => {
                    for word in pretokens(part) {
                        self.encode_word(word, &mut ids);
                    }
                }
            }
        }
        ids
    }

    fn encode_word(&mut self, word: &str, ids: &mut Vec<Id>) {
        if !self.cache.contains_key(word) {
            self.cache
                .insert(word.to_string(), merge_word(self.vocabulary, word));
        }
        let encoded = &self.cache[word];
        self.words += 1;
        self.single += u64::from(encoded.len() == 1);
        ids.extend_from_slice(encoded);
    }
}

/// Joins the pair with the lowest rank, the leftmost first, until none is left.
fn merge_word(vocabulary: &Vocabulary, word: &str) -> Vec<Id> {
    let mut symbols: Vec<Id> = word
        .bytes()
        .map(|byte| vocabulary.byte_ids[usize::from(byte)])
        .collect();
    loop {
        let best = symbols
            .windows(2)
            .enumerate()
            .filter_map(|(at, pair)| Some((vocabulary.merges.get(&(pair[0], pair[1]))?, at)))
            .min_by_key(|(merge, at)| (merge.rank, *at));
        let Some((merge, at)) = best else {
            return symbols;
        };
        symbols[at] = merge.token;
        symbols.remove(at + 1);
    }
}

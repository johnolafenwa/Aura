//! Measures how well a vocabulary fits a corpus.

use crate::display::ratio;
use crate::encoder::{documents, encode_all, Encoded};
use crate::parallel::map;
use crate::texts::Block;
use crate::vocabulary::{Id, Vocabulary};
use std::fmt;

pub struct QualityReport {
    pub documents: usize,
    pub bad: usize,
    pub compression: String,
    pub coverage: String,
    pub entropy: String,
    /// The ids of the documents.
    pub encoded: Encoded,
    bytes: u64,
    whole: String,
    singles: u64,
    longest: usize,
    roundtrip: usize,
}

impl fmt::Display for QualityReport {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(
            f,
            "quality documents={} bad={} bytes={} tokens={} compression={} words={} whole={} \
             coverage={} singles={} longest={} roundtrip={} entropy={}",
            self.documents,
            self.bad,
            self.bytes,
            self.encoded.tokens,
            self.compression,
            self.encoded.words,
            self.whole,
            self.coverage,
            self.singles,
            self.longest,
            self.roundtrip,
            self.entropy
        )
    }
}

/// The entropy of the tokens in bits, with three decimals.
fn entropy(counts: &[u64], total: u64) -> String {
    if total == 0 {
        return "0.000".to_string();
    }
    let sum: f64 = counts
        .iter()
        .filter(|&&count| count > 0)
        .map(|&count| count as f64 * (count as f64).log2())
        .sum();
    let bits = (total as f64).log2() - sum / total as f64;
    let thousandths = (1000.0 * bits + 0.5).floor() as u64;
    format!("{}.{:03}", thousandths / 1000, thousandths % 1000)
}

/// Decodes each document again and counts those that give their text.
fn count_roundtrips(vocabulary: &Vocabulary, texts: &[&str], encoded: &Encoded) -> usize {
    let mut start = 0;
    let parts: Vec<(&[&str], &[u32])> = encoded
        .blocks
        .iter()
        .map(|block| {
            let end = start + documents(block).count();
            let part = (&texts[start..end], block.as_slice());
            start = end;
            part
        })
        .collect();
    let equal = map(&parts, |(texts, block)| {
        let (mut decoded, mut room) = (Block::default(), Vec::new());
        for ids in documents(block) {
            vocabulary
                .decode_into(ids.iter().copied(), &mut decoded, &mut room)
                .expect("the encoder gives known ids");
        }
        texts
            .iter()
            .zip(decoded.iter())
            .filter(|(text, decoded)| *text == decoded)
            .count()
    });
    equal.iter().sum()
}

pub fn measure(vocabulary: &Vocabulary, texts: &[&str], bad: usize) -> QualityReport {
    let encoded = encode_all(vocabulary, texts);
    let roundtrip = count_roundtrips(vocabulary, texts, &encoded);

    let mut counts = vec![0u64; vocabulary.len()];
    for &id in encoded
        .blocks
        .iter()
        .flat_map(|block| documents(block))
        .flatten()
    {
        counts[id as usize] += 1;
    }
    let bytes = texts.iter().map(|text| text.len() as u64).sum();
    let tokens = encoded.tokens as u64;
    let (mut used, mut singles, mut longest) = (0, 0, 0);
    for (id, &count) in (0..).zip(&counts) {
        if count > 0 && !vocabulary.is_special(id as Id) {
            let length = vocabulary.token(id).map_or(0, <[u8]>::len);
            used += 1;
            singles += if length == 1 { count } else { 0 };
            longest = longest.max(length);
        }
    }
    let plain = (vocabulary.len() - vocabulary.specials.len()) as u64;
    QualityReport {
        documents: texts.len(),
        bad,
        compression: ratio(bytes, tokens, 3),
        coverage: ratio(100 * used, plain, 1),
        entropy: entropy(&counts, tokens),
        whole: ratio(100 * encoded.single, encoded.words, 1),
        encoded,
        bytes,
        singles,
        longest,
        roundtrip,
    }
}

//! Measures how well a vocabulary fits a corpus.

use crate::display::ratio;
use crate::error::Result;
use crate::parallel::{decode_all, encode_all};
use crate::vocabulary::{Id, Vocabulary};
use std::fmt;

pub struct QualityReport {
    pub documents: usize,
    pub bad: usize,
    pub compression: String,
    pub coverage: String,
    pub entropy: String,
    bytes: u64,
    tokens: u64,
    words: u64,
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
            self.tokens,
            self.compression,
            self.words,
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

pub fn measure(
    vocabulary: &Vocabulary,
    texts: &[String],
    bad: usize,
    tasks: usize,
) -> Result<QualityReport> {
    let encoded = encode_all(vocabulary, texts, tasks)?;
    let decoded = decode_all(vocabulary, &encoded.documents, tasks)?;
    let roundtrip = texts
        .iter()
        .zip(&decoded)
        .filter(|(text, decoded)| text == decoded)
        .count();

    let mut counts = vec![0u64; vocabulary.len()];
    for &id in encoded.documents.iter().flatten() {
        counts[id as usize] += 1;
    }
    let bytes = texts.iter().map(|text| text.len() as u64).sum();
    let tokens = counts.iter().sum();
    let (mut used, mut singles, mut longest) = (0, 0, 0);
    for (id, &count) in counts.iter().enumerate() {
        if count > 0 && !vocabulary.is_special(id as Id) {
            let length = vocabulary.tokens[id].len();
            used += 1;
            singles += if length == 1 { count } else { 0 };
            longest = longest.max(length);
        }
    }
    let plain = (vocabulary.len() - vocabulary.specials.len()) as u64;
    Ok(QualityReport {
        documents: texts.len(),
        bad,
        compression: ratio(bytes, tokens, 3),
        coverage: ratio(100 * used, plain, 1),
        entropy: entropy(&counts, tokens),
        bytes,
        tokens,
        words: encoded.words,
        whole: ratio(100 * encoded.single, encoded.words, 1),
        singles,
        longest,
        roundtrip,
    })
}

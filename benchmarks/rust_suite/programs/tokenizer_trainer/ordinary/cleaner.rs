//! Normalises the documents of a corpus and drops the poor and repeated ones.

use crate::corpus::Corpus;
use crate::minhash::{signature, NearIndex};
use crate::normalize::normalize;
use std::collections::HashSet;
use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dedup {
    None,
    Exact,
    Near,
}

pub struct CleanOptions {
    pub lowercase: bool,
    pub min_chars: u64,
    pub max_chars: u64,
    pub min_letters: u64,
    pub dedup: Dedup,
    pub threshold: u64,
}

impl Default for CleanOptions {
    fn default() -> Self {
        CleanOptions {
            lowercase: false,
            min_chars: 1,
            max_chars: 1_000_000,
            min_letters: 0,
            dedup: Dedup::Near,
            threshold: 80,
        }
    }
}

#[derive(Default)]
pub struct CleanReport {
    pub read: usize,
    pub bad: usize,
    pub kept: usize,
    pub short: usize,
    pub long: usize,
    pub letters: usize,
    pub duplicate: usize,
    pub near: usize,
    pub chars: u64,
}

impl fmt::Display for CleanReport {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(
            f,
            "clean read={} bad={} kept={} short={} long={} letters={} duplicate={} near={} chars={}",
            self.read,
            self.bad,
            self.kept,
            self.short,
            self.long,
            self.letters,
            self.duplicate,
            self.near,
            self.chars
        )
    }
}

/// The number of code points of a text, of its letters, and of those that show.
struct Counts {
    chars: u64,
    letters: u64,
    visible: u64,
}

fn count(text: &str) -> Counts {
    let mut counts = Counts {
        chars: 0,
        letters: 0,
        visible: 0,
    };
    for c in text.chars() {
        counts.chars += 1;
        counts.letters += u64::from(c.is_ascii_alphabetic() || !c.is_ascii());
        counts.visible += u64::from(c != ' ' && c != '\n');
    }
    counts
}

pub fn clean(corpus: &Corpus, options: &CleanOptions) -> (Vec<String>, CleanReport) {
    let mut report = CleanReport {
        read: corpus.texts.len() + corpus.bad,
        bad: corpus.bad,
        ..CleanReport::default()
    };
    let mut kept = Vec::new();
    let mut seen = HashSet::new();
    let mut index = NearIndex::new(options.threshold);
    for text in &corpus.texts {
        let text = normalize(text, options.lowercase);
        let counts = count(&text);
        if counts.chars < options.min_chars {
            report.short += 1;
            continue;
        }
        if counts.chars > options.max_chars {
            report.long += 1;
            continue;
        }
        if counts.letters * 1000 < options.min_letters * counts.visible {
            report.letters += 1;
            continue;
        }
        if options.dedup != Dedup::None && seen.contains(&text) {
            report.duplicate += 1;
            continue;
        }
        if options.dedup == Dedup::Near {
            if let Some(signature) = signature(&text) {
                if index.is_near(&signature) {
                    report.near += 1;
                    continue;
                }
                index.insert(signature);
            }
        }
        if options.dedup != Dedup::None {
            seen.insert(text.clone());
        }
        report.chars += counts.chars;
        kept.push(text);
    }
    report.kept = kept.len();
    (kept, report)
}

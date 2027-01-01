//! Normalises the documents of a corpus and drops the poor and repeated ones.
//! Each document is normalised and measured on its own, all at once; then one
//! pass in order decides which to keep.

use crate::corpus::{line_blocks, read_lines};
use crate::minhash::{band_keys, is_near, link, signature, Signature, BANDS};
use crate::normalize::{count, normalize_into};
use crate::parallel::{map, map_with};
use crate::texts::{list, Block};
use hashbrown::{DefaultHashBuilder, HashTable};
use std::fmt;
use std::hash::BuildHasher;
use std::ops::Range;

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

/// What the pass in order needs of a document in its clean form.
#[derive(Clone, Copy)]
struct Candidate {
    chars: u64,
    hash: u64,
    /// The keys of its signature's bands.
    keys: [u64; BANDS],
}

/// The documents of some lines that pass the filters which look at one
/// document only, and the counts of the others.
#[derive(Default)]
pub struct CleanBlock {
    texts: Block,
    candidates: Vec<Candidate>,
    /// The signature of each candidate, when near duplicates are dropped.
    signatures: Vec<Signature>,
    report: CleanReport,
}

/// Cleans the documents of a corpus file. Blocks of its lines are cleaned at
/// once, and `finish` then drops the duplicates in order.
pub struct Cleaner {
    options: CleanOptions,
    hasher: DefaultHashBuilder,
}

/// The documents that were kept, in order, are some of those in `blocks`.
pub struct Cleaned {
    blocks: Vec<Block>,
    kept: Vec<bool>,
    pub report: CleanReport,
}

impl Cleaned {
    pub fn texts(&self) -> Vec<&str> {
        let texts = list(&self.blocks);
        let kept = texts.iter().zip(&self.kept).filter(|(_, &kept)| kept);
        kept.map(|(&text, _)| text).collect()
    }
}

/// Room that a thread uses again for each block.
#[derive(Default)]
pub struct Room {
    raw: Vec<u8>,
    hashes: Vec<u64>,
}

impl Cleaner {
    pub fn new(options: CleanOptions) -> Self {
        Cleaner {
            options,
            hasher: DefaultHashBuilder::default(),
        }
    }

    pub fn clean_block(&self, lines: &[u8], room: &mut Room) -> CleanBlock {
        let options = &self.options;
        let mut report = CleanReport::default();
        let mut text = Vec::with_capacity(lines.len());
        let mut ends = Vec::new();
        let mut candidates = Vec::new();
        let mut signatures = Vec::new();
        report.bad = read_lines(lines, |document| {
            report.read += 1;
            room.raw.clear();
            document.append_to(&mut room.raw);
            let start = text.len();
            normalize_into(&room.raw, options.lowercase, &mut text);
            let clean = &text[start..];
            let counts = count(clean);
            let dropped = if counts.chars < options.min_chars {
                &mut report.short
            } else if counts.chars > options.max_chars {
                &mut report.long
            } else if counts.letters * 1000 < options.min_letters * counts.visible {
                &mut report.letters
            } else {
                let mut keys = [0; BANDS];
                if options.dedup == Dedup::Near {
                    let signature = signature(clean, &mut room.hashes);
                    keys = band_keys(&signature);
                    signatures.push(signature);
                }
                let hash = self.hasher.hash_one(clean);
                candidates.push(Candidate {
                    chars: counts.chars,
                    hash,
                    keys,
                });
                ends.push(text.len());
                return;
            };
            *dropped += 1;
            text.truncate(start);
        });
        report.read += report.bad;
        // SAFETY: normalising UTF-8 gives UTF-8: it copies, drops or replaces
        // whole characters.
        let text = unsafe { String::from_utf8_unchecked(text) };
        CleanBlock {
            texts: Block { text, ends },
            candidates,
            signatures,
            report,
        }
    }

    pub fn finish(&self, blocks: Vec<CleanBlock>) -> Cleaned {
        let mut report = CleanReport::default();
        let mut texts = Vec::with_capacity(blocks.len());
        let mut candidates = Vec::new();
        let mut signatures = Vec::with_capacity(blocks.len());
        for block in blocks {
            report.read += block.report.read;
            report.bad += block.report.bad;
            report.short += block.report.short;
            report.long += block.report.long;
            report.letters += block.report.letters;
            texts.push(block.texts);
            candidates.extend(block.candidates);
            signatures.push(block.signatures);
        }
        let kept = match self.options.dedup {
            Dedup::None => vec![true; candidates.len()],
            Dedup::Exact | Dedup::Near => {
                let signatures: Vec<&Signature> = signatures.iter().flatten().collect();
                self.dedup(&list(&texts), &candidates, &signatures, &mut report)
            }
        };
        for (candidate, _) in candidates.iter().zip(&kept).filter(|(_, &kept)| kept) {
            report.kept += 1;
            report.chars += candidate.chars;
        }
        Cleaned {
            blocks: texts,
            kept,
            report,
        }
    }

    /// Whether each document is kept.
    fn dedup(
        &self,
        texts: &[&str],
        candidates: &[Candidate],
        signatures: &[&Signature],
        report: &mut CleanReport,
    ) -> Vec<bool> {
        // The first document with the same text as each.
        let mut seen: HashTable<u32> = HashTable::with_capacity(texts.len());
        let mut firsts = Vec::with_capacity(texts.len());
        for (place, candidate) in candidates.iter().enumerate() {
            let found = seen.entry(
                candidate.hash,
                |&other| texts[other as usize] == texts[place],
                |&other| candidates[other as usize].hash,
            );
            firsts.push(*found.or_insert(place as u32).get());
        }

        let mut kept = vec![true; texts.len()];
        if self.options.dedup == Dedup::Near {
            let bands: Vec<usize> = (0..BANDS).collect();
            let keys = |band: usize| candidates.iter().map(move |candidate| candidate.keys[band]);
            let mut links = map(&bands, |&band| link(keys(band)));
            for (place, &first) in firsts.iter().enumerate() {
                // A copy of an earlier text need not be compared with, so for
                // now it counts as dropped.
                kept[place] = first as usize == place;
                if kept[place]
                    && is_near(signatures, &mut links, &kept, place, self.options.threshold)
                {
                    kept[place] = false;
                    report.near += 1;
                }
            }
        }
        for (place, &first) in firsts.iter().enumerate() {
            if first as usize == place {
                continue;
            }
            // The same text is as near to kept documents as its first copy.
            if kept[first as usize] {
                report.duplicate += 1;
            } else {
                report.near += 1;
            }
            kept[place] = false;
        }
        kept
    }
}

/// Cleans a whole corpus file.
pub fn clean(bytes: &[u8], options: CleanOptions) -> Cleaned {
    let cleaner = Cleaner::new(options);
    let work =
        |room: &mut Room, range: &Range<usize>| cleaner.clean_block(&bytes[range.clone()], room);
    let (blocks, _) = map_with(&line_blocks(bytes), Room::default, work);
    cleaner.finish(blocks)
}

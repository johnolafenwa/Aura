//! Finds groups of nearly equal documents, as is done before training on web text.
//!
//! Each document becomes the set of its three-word runs. MinHash turns the set into
//! 128 numbers, and documents that share four numbers in a row are compared. Only
//! this search is timed as work, not the making of the documents.
use std::collections::{HashMap, HashSet};
use std::time::Instant;

const NUMBERS: usize = 128;
const BAND: usize = 4;

struct Rng {
    state: usize,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// Copies of earlier documents have a few words changed. The others are new.
fn make_documents(count: usize, rng: &mut Rng) -> Vec<String> {
    let mut documents: Vec<Vec<u32>> = Vec::with_capacity(count);
    for i in 0..count {
        if i > 0 && rng.next() % 10 < 4 {
            let mut words = documents[rng.next() % i].clone();
            for _ in 0..rng.next() % 12 {
                let place = rng.next() % words.len();
                words[place] = (rng.next() % 5000) as u32;
            }
            documents.push(words);
        } else {
            let words = (0..80 + rng.next() % 120).map(|_| {
                let word = rng.next();
                (word % (1 + rng.next() % 5000)) as u32
            });
            documents.push(words.collect());
        }
    }
    (documents.iter())
        .map(|words| {
            let words: Vec<String> = words.iter().map(|word| format!("w{word}")).collect();
            words.join(" ")
        })
        .collect()
}

/// Spreads the bits of a hash, as MurmurHash3 does at its end.
fn spread(hash: u32) -> u32 {
    let mut value = hash ^ (hash >> 16);
    value = value.wrapping_mul(0x85EBCA6B);
    value ^= value >> 13;
    value = value.wrapping_mul(0xC2B2AE35);
    value ^ (value >> 16)
}

struct Groups {
    parents: Vec<usize>,
}

impl Groups {
    fn root(&mut self, mut at: usize) -> usize {
        while self.parents[at] != at {
            self.parents[at] = self.parents[self.parents[at]];
            at = self.parents[at];
        }
        at
    }

    /// The lower number stays the root, so the first copy of a document is the one kept.
    fn join(&mut self, left: usize, right: usize) {
        let (a, b) = (self.root(left), self.root(right));
        self.parents[a.max(b)] = a.min(b);
    }
}

const WORDS_IN_RUN: usize = 3;
const SIMILAR: f64 = 0.7;

fn crc_table() -> Vec<u32> {
    (0..256)
        .map(|byte| {
            (0..8).fold(byte, |value, _| {
                if value & 1 == 1 {
                    value >> 1 ^ 0xEDB88320
                } else {
                    value >> 1
                }
            })
        })
        .collect()
}

fn crc32(table: &[u32], text: &str) -> u32 {
    !text.bytes().fold(u32::MAX, |value, byte| {
        table[((value ^ byte as u32) & 0xFF) as usize] ^ value >> 8
    })
}

struct MinHasher {
    table: Vec<u32>,
    factors: Vec<u32>,
    offsets: Vec<u32>,
}

impl MinHasher {
    /// The least value of each of the 128 mixed hashes over all runs of words.
    fn signature(&self, text: &str) -> Vec<u32> {
        let words: Vec<&str> = text.split(' ').collect();
        let runs: HashSet<String> = words
            .windows(WORDS_IN_RUN)
            .map(|run| run.join(" "))
            .collect();
        let mut least = vec![u32::MAX; NUMBERS];
        for run in &runs {
            let hash = spread(crc32(&self.table, run));
            for (i, low) in least.iter_mut().enumerate() {
                let value = hash
                    .wrapping_mul(self.factors[i])
                    .wrapping_add(self.offsets[i]);
                *low = value.min(*low);
            }
        }
        least
    }
}

struct BandIndex {
    /// One table for each band of four numbers: the documents that have them.
    tables: Vec<HashMap<[u32; BAND], Vec<usize>>>,
}

impl BandIndex {
    /// Adds a document and returns the earlier ones that share a band with it.
    fn add(&mut self, document: usize, signature: &[u32]) -> HashSet<usize> {
        let mut found = HashSet::new();
        for (table, band) in self.tables.iter_mut().zip(signature.chunks_exact(BAND)) {
            let documents = table.entry(band.try_into().unwrap()).or_default();
            found.extend(documents.iter().copied());
            documents.push(document);
        }
        found
    }
}

fn similarity(left: &[u32], right: &[u32]) -> f64 {
    let same = left.iter().zip(right).filter(|(a, b)| a == b).count();
    same as f64 / NUMBERS as f64
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 337 };
    let documents = make_documents(count, &mut rng);
    let mut hasher = MinHasher {
        table: crc_table(),
        factors: Vec::new(),
        offsets: Vec::new(),
    };
    for _ in 0..NUMBERS {
        hasher.factors.push((rng.next() * 2 + 1) as u32);
        hasher.offsets.push(rng.next() as u32);
    }

    let started = Instant::now();
    let signatures: Vec<Vec<u32>> = (documents.iter())
        .map(|document| hasher.signature(document))
        .collect();
    let mut index = BandIndex {
        tables: vec![HashMap::new(); NUMBERS / BAND],
    };
    let mut groups = Groups {
        parents: (0..count).collect(),
    };
    let (mut compared, mut similar) = (0, 0);
    for (i, signature) in signatures.iter().enumerate() {
        for earlier in index.add(i, signature) {
            compared += 1;
            if similarity(signature, &signatures[earlier]) >= SIMILAR {
                similar += 1;
                groups.join(i, earlier);
            }
        }
    }
    let (mut kept, mut checksum) = (0, 0);
    for i in 0..count {
        let root = groups.root(i);
        kept += (root == i) as usize;
        checksum = (checksum * 31 + root) % 1000000007;
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());

    for value in signatures.iter().flatten() {
        checksum = (checksum * 31 + *value as usize) % 1000000007;
    }
    println!(
        "near_duplicates documents={count} compared={compared} similar={similar} kept={kept} checksum={checksum}"
    );
}

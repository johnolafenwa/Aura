//! Finds groups of nearly equal documents, as is done before training on web text.
//!
//! Runs of words are hashed where they lie in the text, and the 128 least values are
//! updated as one block. Each band table links documents with equal bands through a list
//! of numbers, so that adding a document allocates nothing.
use hashbrown::hash_map::{Entry, HashMap};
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

/// The least number of equal places for a similarity of 0.7.
const SIMILAR: usize = 90;
const NONE: u32 = u32::MAX;

type Block = [u32; NUMBERS];

struct MinHasher {
    factors: Block,
    offsets: Block,
}

impl MinHasher {
    fn signature(&self, text: &[u8]) -> Block {
        let mut least = [u32::MAX; NUMBERS];
        // Where this word and the two before it start.
        let mut starts = [0; 3];
        for (word, end) in memchr::memchr_iter(b' ', text)
            .chain([text.len()])
            .enumerate()
        {
            if word >= 2 {
                let hash = spread(crc32fast::hash(&text[starts[0]..end]));
                for ((low, factor), offset) in
                    least.iter_mut().zip(&self.factors).zip(&self.offsets)
                {
                    *low = hash.wrapping_mul(*factor).wrapping_add(*offset).min(*low);
                }
            }
            starts = [starts[1], starts[2], end + 1];
        }
        least
    }
}

fn similarity(left: &Block, right: &Block) -> usize {
    left.iter().zip(right).map(|(a, b)| (a == b) as usize).sum()
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 337 };
    let documents = make_documents(count, &mut rng);
    let mut hasher = MinHasher {
        factors: [0; NUMBERS],
        offsets: [0; NUMBERS],
    };
    for i in 0..NUMBERS {
        hasher.factors[i] = (rng.next() * 2 + 1) as u32;
        hasher.offsets[i] = rng.next() as u32;
    }

    let started = Instant::now();
    let signatures: Vec<Block> = (documents.iter())
        .map(|document| hasher.signature(document.as_bytes()))
        .collect();
    let mut groups = Groups {
        parents: (0..count).collect(),
    };
    // For each band and document, the last earlier document with the same band.
    let mut earlier = vec![NONE; count * NUMBERS / BAND];
    let mut last: HashMap<[u32; BAND], u32> = HashMap::with_capacity(count);
    for band in 0..NUMBERS / BAND {
        last.clear();
        for (i, signature) in signatures.iter().enumerate() {
            let key = signature[band * BAND..][..BAND].try_into().unwrap();
            match last.entry(key) {
                Entry::Occupied(mut entry) => {
                    earlier[i * NUMBERS / BAND + band] = entry.insert(i as u32);
                }
                Entry::Vacant(entry) => {
                    entry.insert(i as u32);
                }
            }
        }
    }
    let mut seen_by = vec![NONE; count];
    let (mut compared, mut similar) = (0, 0);
    for (i, signature) in signatures.iter().enumerate() {
        for band in 0..NUMBERS / BAND {
            let mut other = earlier[i * NUMBERS / BAND + band];
            while other != NONE {
                if seen_by[other as usize] != i as u32 {
                    seen_by[other as usize] = i as u32;
                    compared += 1;
                    if similarity(signature, &signatures[other as usize]) >= SIMILAR {
                        similar += 1;
                        groups.join(i, other as usize);
                    }
                }
                other = earlier[other as usize * NUMBERS / BAND + band];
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

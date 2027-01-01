//! Learns a three-word language model from text and ranks new documents by how odd they are.
//!
//! A run of words is one number: a pair is its place in the table of pairs, and a triple is
//! a pair's place and a word. Each word of the training text is looked up only once.
use hashbrown::hash_map::{Entry, HashMap};

const STARTS: [&str; 16] = [
    "b", "br", "c", "d", "f", "gl", "h", "k", "l", "m", "n", "p", "s", "st", "t", "w",
];
const MIDDLES: [&str; 8] = ["a", "e", "i", "o", "u", "ai", "ee", "ou"];
const WORDS: usize = 20000;
const BACK_OFF: f64 = 0.4;

struct Rng {
    state: usize,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn make_word(id: usize) -> String {
    let mut word = String::new();
    let mut left = id;
    loop {
        word += STARTS[left % 16];
        word += MIDDLES[left / 16 % 8];
        left /= 128;
        if left == 0 {
            return word;
        }
    }
}

/// A word mostly depends on the one before it. A share of the words, `noise` in 16, is random.
fn make_document(length: usize, noise: usize, words: &[String], rng: &mut Rng) -> String {
    let mut text = String::with_capacity(length * 7);
    let mut last = 0;
    for i in 0..length {
        if rng.next() % 16 < noise {
            last = rng.next();
            last %= 1 + rng.next() % WORDS;
        } else {
            last = (last * 7919 + rng.next() % 4 * 61 + 17) % (WORDS / 4);
        }
        if i > 0 {
            text.push(' ');
        }
        text += &words[last];
    }
    text
}

const UNKNOWN: u32 = 0;
const BEGIN: u32 = 1;
const NONE: u32 = u32::MAX;

fn key(high: u32, low: u32) -> u64 {
    (high as u64) << 32 | low as u64
}

/// Counts of runs. Each run has a number, given in the order they came up.
#[derive(Default)]
struct Runs {
    numbers: HashMap<u64, u32>,
    counts: Vec<u32>,
}

impl Runs {
    fn add(&mut self, run: u64) -> u32 {
        let next = self.counts.len() as u32;
        let number = *self.numbers.entry(run).or_insert(next);
        if number == next {
            self.counts.push(0);
        }
        self.counts[number as usize] += 1;
        number
    }

    fn find(&self, run: u64) -> u32 {
        self.numbers.get(&run).copied().unwrap_or(NONE)
    }

    fn len(&self) -> usize {
        self.counts.len()
    }
}

struct Model<'a> {
    ids: HashMap<&'a [u8], u32>,
    total: u64,
    singles: Vec<u32>,
    pairs: Runs,
    triples: Runs,
}

fn split(document: &str) -> impl Iterator<Item = &[u8]> {
    let mut start = 0;
    let bytes = document.as_bytes();
    memchr::memchr_iter(b' ', bytes)
        .chain([bytes.len()])
        .map(move |end| &bytes[std::mem::replace(&mut start, end + 1)..end])
}

impl<'a> Model<'a> {
    fn new(documents: &'a [String]) -> Model<'a> {
        // First every word gets a number, then the rare ones are given up.
        let mut ids: HashMap<&[u8], u32> = HashMap::new();
        let mut counts: Vec<u32> = Vec::new();
        let mut text: Vec<u32> = Vec::new();
        for document in documents {
            for word in split(document) {
                let id = match ids.entry(word) {
                    Entry::Occupied(entry) => *entry.get(),
                    Entry::Vacant(entry) => {
                        counts.push(0);
                        *entry.insert(counts.len() as u32 - 1)
                    }
                };
                counts[id as usize] += 1;
                text.push(id);
            }
            text.push(NONE);
        }
        let mut singles = vec![0, 0];
        let new_ids: Vec<u32> = (counts.iter())
            .map(|&count| {
                if count == 1 {
                    return UNKNOWN;
                }
                singles.push(0);
                singles.len() as u32 - 1
            })
            .collect();
        ids.values_mut().for_each(|id| *id = new_ids[*id as usize]);

        let (mut pairs, mut triples) = (Runs::default(), Runs::default());
        for document in text.split(|id| *id == NONE) {
            if document.is_empty() {
                continue;
            }
            let mut last = BEGIN;
            let mut pair = pairs.add(key(BEGIN, BEGIN));
            singles[BEGIN as usize] += 1;
            for id in document {
                let word = new_ids[*id as usize];
                singles[word as usize] += 1;
                triples.add(key(pair, word));
                pair = pairs.add(key(last, word));
                last = word;
            }
        }
        Model {
            ids,
            total: (text.len() - documents.len()) as u64,
            singles,
            pairs,
            triples,
        }
    }

    fn perplexity(&self, document: &str) -> f64 {
        let mut sum = 0.0;
        let mut words = 0;
        let mut last = BEGIN;
        let mut before = self.pairs.find(key(BEGIN, BEGIN));
        let total = (self.total + self.singles.len() as u64) as f64;
        for text in split(document) {
            let word = self.ids.get(text).copied().unwrap_or(UNKNOWN);
            let pair = self.pairs.find(key(last, word));
            // A triple can only be known if both of its pairs are.
            let triple = if before != NONE && pair != NONE {
                self.triples.find(key(before, word))
            } else {
                NONE
            };
            let chance = if triple != NONE {
                self.triples.counts[triple as usize] as f64
                    / self.pairs.counts[before as usize] as f64
            } else if pair != NONE {
                BACK_OFF * self.pairs.counts[pair as usize] as f64
                    / self.singles[last as usize] as f64
            } else {
                BACK_OFF * BACK_OFF * ((self.singles[word as usize] + 1) as f64 / total)
            };
            sum += chance.ln();
            words += 1;
            last = word;
            before = pair;
        }
        (-sum / words as f64).exp()
    }
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 353 };
    let words: Vec<String> = (0..WORDS).map(make_word).collect();
    let training: Vec<String> = (0..count)
        .map(|_| make_document(100 + rng.next() % 400, 3, &words, &mut rng))
        .collect();
    let model = Model::new(&training);
    let mut scored: Vec<(usize, f64)> = (0..count / 2)
        .map(|i| {
            let length = 50 + rng.next() % 200;
            let noise = rng.next() % 17;
            let document = make_document(length, noise, &words, &mut rng);
            (i, model.perplexity(&document))
        })
        .collect();
    scored.sort_by(|a, b| a.1.total_cmp(&b.1));
    // Only the more likely half is kept.
    let kept = scored.len() / 2;
    let (mut sum, mut checksum) = (0.0, 0);
    for (document, perplexity) in &scored[..kept] {
        sum += perplexity;
        checksum = (checksum * 31 + document) % 1000000007;
        checksum = (checksum * 31 + (perplexity * 100.0).round_ties_even() as usize) % 1000000007;
    }
    println!(
        "ngram_model documents={count} vocabulary={} words={} pairs={} triples={} kept={kept} mean={:.3} limit={:.3} checksum={checksum}",
        model.singles.len(),
        model.total,
        model.pairs.len(),
        model.triples.len(),
        sum / kept as f64,
        scored[kept].1
    );
}

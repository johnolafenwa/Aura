//! Full-text search with the same index as the Aura version: plain lists of document
//! numbers and word counts, all of them scored with BM25. The expert version is
//! tantivy, which packs the lists into blocks and can skip some.
use std::collections::HashMap;

const WORDS: i64 = 5000;
const BEST: usize = 10;
const K1: f32 = 1.2;
const B: f32 = 0.75;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }

    /// Low numbers come up much more often than high ones, as in real text.
    fn word(&mut self) -> i64 {
        self.next() % WORDS * (self.next() % WORDS) / WORDS
    }
}

struct Postings {
    documents: Vec<usize>,
    counts: Vec<i64>,
}

#[derive(Default)]
struct Index {
    words: HashMap<String, Postings>,
    lengths: Vec<usize>,
    total_length: usize,
}

impl Index {
    fn add(&mut self, text: &str) {
        let document = self.lengths.len();
        let mut length = 0;
        for word in text.split(' ') {
            length += 1;
            match self.words.get_mut(word) {
                Some(postings) => {
                    if postings.documents.last() == Some(&document) {
                        *postings.counts.last_mut().unwrap() += 1;
                    } else {
                        postings.documents.push(document);
                        postings.counts.push(1);
                    }
                }
                None => {
                    let postings = Postings {
                        documents: vec![document],
                        counts: vec![1],
                    };
                    self.words.insert(word.to_string(), postings);
                }
            }
        }
        self.lengths.push(length);
        self.total_length += length;
    }
}

struct Hit {
    score: f32,
    document: usize,
}

/// The ten best hits, best first. Equal scores keep the lower document first.
#[derive(Default)]
struct Best {
    hits: Vec<Hit>,
}

impl Best {
    fn offer(&mut self, score: f32, document: usize) {
        if self.hits.len() == BEST && score <= self.hits[BEST - 1].score {
            return;
        }
        let mut at = self.hits.len();
        while at > 0 && self.hits[at - 1].score < score {
            at -= 1;
        }
        self.hits.insert(at, Hit { score, document });
        self.hits.truncate(BEST);
    }
}

/// How BM25 scores one word: a weight, and a part that depends on the length.
struct Scorer {
    weight: f32,
    norms: Vec<f32>,
}

impl Scorer {
    fn new(index: &Index, postings: &Postings) -> Self {
        let documents = index.lengths.len() as f32;
        let found = postings.documents.len() as f32;
        let ratio = (documents - found + 0.5) / (found + 0.5);
        let average = index.total_length as f32 / documents;
        let norms = (0..41)
            .map(|length| K1 * (1.0 - B + B * length as f32 / average))
            .collect();
        Scorer {
            weight: (1.0 + ratio).ln() * (1.0 + K1),
            norms,
        }
    }

    fn score(&self, count: i64, length: usize) -> f32 {
        let value = count as f32;
        self.weight * (value / (value + self.norms[length]))
    }
}

fn search_one(index: &Index, word: &str) -> Best {
    let mut best = Best::default();
    if let Some(postings) = index.words.get(word) {
        let how = Scorer::new(index, postings);
        for (document, count) in postings.documents.iter().zip(&postings.counts) {
            best.offer(how.score(*count, index.lengths[*document]), *document);
        }
    }
    best
}

/// Documents with either word.
fn search_either(index: &Index, first: &str, second: &str) -> Best {
    let Some(a) = index.words.get(first) else {
        return search_one(index, second);
    };
    let Some(b) = index.words.get(second) else {
        return search_one(index, first);
    };
    let how_a = Scorer::new(index, a);
    let how_b = Scorer::new(index, b);
    let mut best = Best::default();
    let (mut i, mut j) = (0, 0);
    while i < a.documents.len() || j < b.documents.len() {
        let left = a.documents.get(i).copied().unwrap_or(index.lengths.len());
        let right = b.documents.get(j).copied().unwrap_or(index.lengths.len());
        let document = left.min(right);
        let mut score = 0.0;
        if left == document {
            score += how_a.score(a.counts[i], index.lengths[document]);
            i += 1;
        }
        if right == document {
            score += how_b.score(b.counts[j], index.lengths[document]);
            j += 1;
        }
        best.offer(score, document);
    }
    best
}

/// Documents with both words, and how many there are.
fn search_both(index: &Index, first: &str, second: &str) -> (usize, Best) {
    let mut best = Best::default();
    let mut matches = 0;
    let (Some(a), Some(b)) = (index.words.get(first), index.words.get(second)) else {
        return (matches, best);
    };
    let how_a = Scorer::new(index, a);
    let how_b = Scorer::new(index, b);
    let (mut i, mut j) = (0, 0);
    while i < a.documents.len() && j < b.documents.len() {
        let document = a.documents[i];
        if document < b.documents[j] {
            i += 1;
        } else if document > b.documents[j] {
            j += 1;
        } else {
            let length = index.lengths[document];
            let score = how_a.score(a.counts[i], length) + how_b.score(b.counts[j], length);
            matches += 1;
            best.offer(score, document);
            i += 1;
            j += 1;
        }
    }
    (matches, best)
}

fn main() {
    let documents: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let queries: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 113 };
    let mut index = Index::default();
    for _ in 0..documents {
        let length = 5 + rng.next() % 36;
        let words: Vec<String> = (0..length).map(|_| format!("w{}", rng.word())).collect();
        index.add(&words.join(" "));
    }
    let mut matches = 0;
    let mut checksum = 0;
    for _ in 0..queries {
        let first = format!("w{}", rng.word());
        let second = format!("w{}", WORDS / 2 + rng.next() % (WORDS / 2));
        let third = format!("w{}", rng.next() % 100);
        let one = search_one(&index, &first);
        let either = search_either(&index, &first, &second);
        let (found, both) = search_both(&index, &first, &third);
        matches += found;
        for hit in one.hits.iter().chain(&either.hits).chain(&both.hits) {
            checksum = (checksum * 31 + hit.document as u64) % 1000000007;
        }
    }
    println!(
        "tantivy_search documents={documents} queries={} matches={matches} checksum={checksum}",
        queries * 3
    );
}

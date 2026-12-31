//! Learns a three-word language model from text and ranks new documents by how odd they are.
//!
//! It counts runs of one, two and three words. A run that was never seen falls back
//! to the shorter one at a lower weight. Documents with a low perplexity read like
//! the training text, which is how web text is filtered.
use std::collections::HashMap;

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

const UNKNOWN: i64 = 0;
const BEGIN: i64 = 1;

struct Model {
    /// Words seen twice or more. The others share one id.
    ids: HashMap<String, i64>,
    total: i64,
    singles: Vec<i64>,
    pairs: HashMap<(i64, i64), i64>,
    triples: HashMap<(i64, i64, i64), i64>,
}

impl Model {
    fn new(documents: &[String]) -> Model {
        let mut counts: HashMap<&str, i64> = HashMap::new();
        for word in documents.iter().flat_map(|document| document.split(' ')) {
            *counts.entry(word).or_insert(0) += 1;
        }
        let ids: HashMap<String, i64> = (counts.iter())
            .filter(|(_, count)| **count > 1)
            .zip(2..)
            .map(|((word, _), id)| (word.to_string(), id))
            .collect();
        let mut model = Model {
            total: 0,
            singles: vec![0; ids.len() + 2],
            ids,
            pairs: HashMap::new(),
            triples: HashMap::new(),
        };
        for document in documents {
            model.learn(document);
        }
        model
    }

    fn encode(&self, document: &str) -> Vec<i64> {
        let mut ids = vec![BEGIN, BEGIN];
        for word in document.split(' ') {
            ids.push(self.ids.get(word).copied().unwrap_or(UNKNOWN));
        }
        ids
    }

    fn learn(&mut self, document: &str) {
        let ids = self.encode(document);
        self.singles[BEGIN as usize] += 1;
        // The words that start a document follow the pair (BEGIN, BEGIN).
        for pair in ids.windows(2) {
            *self.pairs.entry((pair[0], pair[1])).or_insert(0) += 1;
        }
        for triple in ids.windows(3) {
            self.singles[triple[2] as usize] += 1;
            self.total += 1;
            let key = (triple[0], triple[1], triple[2]);
            *self.triples.entry(key).or_insert(0) += 1;
        }
    }

    /// How likely the last word is after the two before it.
    fn chance(&self, first: i64, second: i64, word: i64) -> f64 {
        if let Some(count) = self.triples.get(&(first, second, word)) {
            return *count as f64 / self.pairs[&(first, second)] as f64;
        }
        if let Some(count) = self.pairs.get(&(second, word)) {
            return BACK_OFF * *count as f64 / self.singles[second as usize] as f64;
        }
        let total = self.total + self.singles.len() as i64;
        BACK_OFF * BACK_OFF * ((self.singles[word as usize] + 1) as f64 / total as f64)
    }

    fn perplexity(&self, document: &str) -> f64 {
        let ids = self.encode(document);
        let sum: f64 = (ids.windows(3))
            .map(|ids| self.chance(ids[0], ids[1], ids[2]).ln())
            .sum();
        (-sum / (ids.len() - 2) as f64).exp()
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

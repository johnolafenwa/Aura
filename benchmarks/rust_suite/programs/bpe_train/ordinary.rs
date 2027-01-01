//! Learns the merges of a byte-pair tokenizer from a text, as GPT-style tokenizers are trained.
//!
//! It counts the words, then joins the most common pair of symbols again and
//! again. Pair counts are updated after each merge instead of being counted anew.
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

const STARTS: [&str; 16] = [
    "b", "br", "c", "d", "f", "gl", "h", "k", "l", "m", "n", "p", "s", "st", "t", "w",
];
const MIDDLES: [&str; 8] = ["a", "e", "i", "o", "u", "ai", "ee", "ou"];
const ENDS: [&str; 8] = ["", "n", "r", "s", "ng", "ck", "ly", "tion"];

struct Rng {
    state: usize,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn make_word(rng: &mut Rng) -> String {
    let mut word = String::new();
    for _ in 0..1 + rng.next() % 4 {
        let r = rng.next();
        word += STARTS[r % 16];
        word += MIDDLES[r / 16 % 8];
    }
    word + ENDS[rng.next() % 8]
}

/// Early words of the pool are common and late ones are rare.
fn make_text(count: usize, rng: &mut Rng) -> String {
    let pool: Vec<String> = (0..count / 8 + 1).map(|_| make_word(rng)).collect();
    let mut parts = Vec::with_capacity(count);
    for _ in 0..count {
        let id = rng.next();
        parts.push(pool[id % (1 + rng.next() % pool.len())].as_str());
    }
    parts.join(" ")
}

type Pair = (i64, i64);

/// The best candidate has the highest count. Among equals, the smaller pair wins.
type Candidate = (i64, Reverse<Pair>);

struct Change {
    pair: Pair,
    delta: i64,
}

struct Word {
    symbols: Vec<i64>,
    count: i64,
}

impl Word {
    /// Joins every `pair` into `joined`, and lists the pairs that went away or appeared.
    fn merge(&mut self, pair: Pair, joined: i64) -> Vec<Change> {
        let mut changes = Vec::new();
        let mut result: Vec<i64> = Vec::new();
        let mut i = 0;
        while i < self.symbols.len() {
            if self.symbols[i] != pair.0 || self.symbols.get(i + 1) != Some(&pair.1) {
                result.push(self.symbols[i]);
                i += 1;
                continue;
            }
            let mut change = |left, right, delta| {
                changes.push(Change {
                    pair: (left, right),
                    delta,
                })
            };
            if let Some(&before) = result.last() {
                change(before, pair.0, -1);
                change(before, joined, 1);
            }
            if let Some(&after) = self.symbols.get(i + 2) {
                change(pair.1, after, -1);
                change(joined, after, 1);
            }
            result.push(joined);
            i += 2;
        }
        self.symbols = result;
        changes
    }
}

struct Trainer {
    words: Vec<Word>,
    counts: HashMap<Pair, i64>,
    /// The words that hold each pair, or held it once.
    places: HashMap<Pair, HashSet<usize>>,
}

impl Trainer {
    fn add(&mut self, pair: Pair, count: i64, word: usize) {
        *self.counts.entry(pair).or_insert(0) += count;
        if count > 0 {
            self.places.entry(pair).or_default().insert(word);
        }
    }

    fn count_pairs(&mut self) {
        for index in 0..self.words.len() {
            let count = self.words[index].count;
            let symbols = self.words[index].symbols.clone();
            for pair in symbols.windows(2) {
                self.add((pair[0], pair[1]), count, index);
            }
        }
    }

    fn learn(&mut self, merges: usize) -> Vec<Candidate> {
        self.count_pairs();
        let mut queue: BinaryHeap<Candidate> = self
            .counts
            .iter()
            .map(|(pair, count)| (*count, Reverse(*pair)))
            .collect();
        let mut learned = Vec::new();
        while learned.len() < merges {
            let Some((queued, Reverse(pair))) = queue.pop() else {
                break;
            };
            let count = self.count_of(pair);
            if count != queued {
                // The count fell since the pair was queued.
                if count > 0 {
                    queue.push((count, Reverse(pair)));
                }
                continue;
            }
            if count == 0 {
                break;
            }
            let joined = 256 + learned.len() as i64;
            learned.push((count, Reverse(pair)));
            let mut touched = HashSet::new();
            for index in self.places.remove(&pair).unwrap_or_default() {
                let changes = self.words[index].merge(pair, joined);
                let times = self.words[index].count;
                for change in changes {
                    self.add(change.pair, change.delta * times, index);
                    if change.delta > 0 {
                        touched.insert(change.pair);
                    }
                }
            }
            self.counts.remove(&pair);
            for pair in touched {
                queue.push((self.count_of(pair), Reverse(pair)));
            }
        }
        learned
    }

    fn count_of(&self, pair: Pair) -> i64 {
        self.counts.get(&pair).copied().unwrap_or(0)
    }
}

fn count_words(text: &str) -> Trainer {
    let mut counts: HashMap<&str, i64> = HashMap::new();
    for word in text.split(' ') {
        *counts.entry(word).or_insert(0) += 1;
    }
    let words = counts
        .into_iter()
        .map(|(word, count)| Word {
            symbols: word.bytes().map(|byte| byte as i64).collect(),
            count,
        })
        .collect();
    Trainer {
        words,
        counts: HashMap::new(),
        places: HashMap::new(),
    }
}

/// Spells out every token, to report the longest one.
fn longest_token(learned: &[Candidate]) -> String {
    let mut spelled: Vec<Vec<u8>> = (0..=255).map(|byte| vec![byte]).collect();
    let mut longest = 0;
    for (_, Reverse((left, right))) in learned {
        let token = [&spelled[*left as usize][..], &spelled[*right as usize]].concat();
        if token.len() > spelled[longest].len() {
            longest = spelled.len();
        }
        spelled.push(token);
    }
    String::from_utf8_lossy(&spelled[longest]).into_owned()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let count = args[1].parse().unwrap();
    let mut rng = Rng { state: 307 };
    let text = make_text(count, &mut rng);
    let mut trainer = count_words(&text);
    let learned = trainer.learn(args[2].parse().unwrap());
    let mut checksum = 0;
    for (count, Reverse((left, right))) in &learned {
        for value in [left, right, count] {
            checksum = (checksum * 31 + value) % 1000000007;
        }
    }
    let tokens: i64 = trainer
        .words
        .iter()
        .map(|word| word.symbols.len() as i64 * word.count)
        .sum();
    println!(
        "bpe_train words={count} different={} merges={} tokens={tokens} longest={} checksum={checksum}",
        trainer.words.len(),
        learned.len(),
        longest_token(&learned)
    );
}

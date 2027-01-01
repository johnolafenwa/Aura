//! Scores a model's answers against the right ones with BLEU, ROUGE-L and edit distance.
//!
//! The words of a pair get small numbers, so that a run of four words fits in 64 bits and
//! runs are matched by sorting. RapidFuzz finds subsequences and distances 64 places at once.
use rapidfuzz::distance::{lcs_seq, levenshtein};
use std::time::Instant;

const STARTS: [&str; 16] = [
    "b", "br", "c", "d", "f", "gl", "h", "k", "l", "m", "n", "p", "s", "st", "t", "w",
];
const MIDDLES: [&str; 8] = ["a", "e", "i", "o", "u", "ai", "ee", "ou"];
const LONGEST_RUN: usize = 4;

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

struct Pair {
    answer: String,
    reference: String,
}

/// The answer is the reference with words changed, left out, added and misspelled.
fn make_pair(words: &[String], rng: &mut Rng) -> Pair {
    let mut answer: Vec<String> = Vec::new();
    let mut reference: Vec<&str> = Vec::new();
    let changes = rng.next() % 12;
    for _ in 0..8 + rng.next() % 40 {
        let id = rng.next();
        let word = &words[id % (1 + rng.next() % words.len())];
        let other = &words[rng.next() % 200];
        let style = if rng.next() % 12 < changes {
            rng.next() % 32
        } else {
            32
        };
        match style {
            0..8 => answer.push(other.clone()),
            8..12 => answer.extend([other.clone(), word.clone()]),
            12..18 => answer.push(format!("{}a", &word[1..])),
            18..22 => answer.push(word.to_uppercase()),
            22..26 => {}
            _ => answer.push(word.clone()),
        }
        reference.push(word);
    }
    Pair {
        answer: answer.join(" "),
        reference: reference.join(" "),
    }
}

#[derive(Default)]
struct BleuCounts {
    answer_words: usize,
    reference_words: usize,
    /// How many runs of each length the answer has, and how many are in the reference.
    total: [usize; LONGEST_RUN],
    shared: [usize; LONGEST_RUN],
}

/// The score from 0 to 100, with the smoothing sacreBLEU uses for lengths without a match.
fn bleu(counts: &BleuCounts) -> f64 {
    if counts.shared.iter().sum::<usize>() == 0 {
        return 0.0;
    }
    let (mut logs, mut lengths, mut smooth) = (0.0, 0, 1.0);
    for (&total, &shared) in counts.total.iter().zip(&counts.shared) {
        if total == 0 {
            break;
        }
        lengths += 1;
        if shared == 0 {
            smooth *= 2.0;
            logs += (100.0 / (smooth * total as f64)).ln();
        } else {
            logs += (100.0 * shared as f64 / total as f64).ln();
        }
    }
    let penalty = if counts.answer_words < counts.reference_words {
        (1.0 - counts.reference_words as f64 / counts.answer_words as f64).exp()
    } else {
        1.0
    };
    penalty * (logs / lengths as f64).exp()
}

/// Numbers the words of one pair. A slot belongs to the pair that wrote it last.
struct Numbers {
    slots: Vec<(u32, u16)>,
    pair: u32,
    next: u16,
    places: Vec<(u32, u32)>,
}

fn hash(word: &[u8]) -> u32 {
    word.iter().fold(0x811C9DC5, |hash: u32, byte| {
        (hash ^ *byte as u32).wrapping_mul(0x01000193)
    })
}

impl Numbers {
    /// Splits `text`, which is `offset` bytes into `all`, and writes the number of each word.
    fn split(&mut self, all: &[u8], offset: usize, end: usize, out: &mut Vec<u16>) {
        out.clear();
        let mut start = offset;
        for at in offset..=end {
            if at < end && all[at] != b' ' {
                continue;
            }
            if at > start {
                let word = &all[start..at];
                let mut slot = hash(word) as usize & 1023;
                loop {
                    let (pair, number) = self.slots[slot];
                    if pair != self.pair {
                        self.slots[slot] = (self.pair, self.next);
                        self.places.push((start as u32, at as u32));
                        out.push(self.next);
                        self.next += 1;
                        break;
                    }
                    let (from, to) = self.places[number as usize - 1];
                    if &all[from as usize..to as usize] == word {
                        out.push(number);
                        break;
                    }
                    slot = (slot + 1) & 1023;
                }
            }
            start = at + 1;
        }
    }
}

fn sorted_runs(words: &[u16], length: usize, out: &mut Vec<u64>) {
    out.clear();
    out.extend(
        (words.windows(length)).map(|run| run.iter().fold(0, |key, word| key << 16 | *word as u64)),
    );
    out.sort_unstable();
}

/// How many items two sorted lists share, each used once.
fn shared(left: &[u64], right: &[u64]) -> usize {
    let (mut i, mut j, mut count) = (0, 0, 0);
    while i < left.len() && j < right.len() {
        let (a, b) = (left[i], right[j]);
        count += (a == b) as usize;
        i += (a <= b) as usize;
        j += (b <= a) as usize;
    }
    count
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 359 };
    let words: Vec<String> = (0..5000).map(make_word).collect();
    let pairs: Vec<Pair> = (0..count).map(|_| make_pair(&words, &mut rng)).collect();

    let started = Instant::now();
    let mut corpus = BleuCounts::default();
    let (mut bleu_sum, mut rouge_sum, mut edits_sum) = (0.0, 0.0, 0.0);
    let mut checksum = 0;
    let mut numbers = Numbers {
        slots: vec![(0, 0); 1024],
        pair: 0,
        next: 1,
        places: Vec::new(),
    };
    let mut text = Vec::new();
    let (mut answer_words, mut reference_words) = (Vec::new(), Vec::new());
    let (mut left, mut right) = (Vec::new(), Vec::new());
    for pair in &pairs {
        text.clear();
        text.extend_from_slice(pair.answer.as_bytes());
        text.extend_from_slice(pair.reference.as_bytes());
        text.make_ascii_lowercase();
        let (answer, reference) = text.split_at(pair.answer.len());
        numbers.pair += 1;
        numbers.next = 1;
        numbers.places.clear();
        numbers.split(&text, 0, answer.len(), &mut answer_words);
        numbers.split(&text, answer.len(), text.len(), &mut reference_words);
        let mut counts = BleuCounts {
            answer_words: answer_words.len(),
            reference_words: reference_words.len(),
            ..Default::default()
        };
        for length in 1..=LONGEST_RUN {
            sorted_runs(&answer_words, length, &mut left);
            sorted_runs(&reference_words, length, &mut right);
            counts.total[length - 1] = left.len();
            counts.shared[length - 1] = shared(&left, &right);
        }
        let common = lcs_seq::similarity(
            answer_words.iter().copied(),
            reference_words.iter().copied(),
        );
        let edits = levenshtein::distance(answer.iter().copied(), reference.iter().copied());
        bleu_sum += bleu(&counts);
        corpus.answer_words += counts.answer_words;
        corpus.reference_words += counts.reference_words;
        for i in 0..LONGEST_RUN {
            corpus.total[i] += counts.total[i];
            corpus.shared[i] += counts.shared[i];
        }
        let both = counts.answer_words + counts.reference_words;
        rouge_sum += 2.0 * common as f64 / both as f64;
        edits_sum += edits as f64 / answer.len().max(reference.len()) as f64;
        checksum = (checksum * 31 + common) % 1000000007;
        checksum = (checksum * 31 + edits) % 1000000007;
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());

    for shared in corpus.shared {
        checksum = (checksum * 31 + shared) % 1000000007;
    }
    let n = count as f64;
    println!(
        "text_scores pairs={count} words={} corpus_bleu={:.4} mean_bleu={:.4} rouge_l={:.5} edits={:.5} checksum={checksum}",
        corpus.reference_words,
        bleu(&corpus),
        bleu_sum / n,
        rouge_sum / n,
        edits_sum / n
    );
}

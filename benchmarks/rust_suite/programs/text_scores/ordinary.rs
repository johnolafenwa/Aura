//! Scores a model's answers against the right ones with BLEU, ROUGE-L and edit distance.
//!
//! BLEU counts shared runs of one to four words. ROUGE-L uses the longest common
//! subsequence of words, and the edit distance works on letters. Only the scoring
//! is timed as work.
use std::collections::HashMap;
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

fn count_runs<'a, 'b>(words: &'a [&'b str], length: usize) -> HashMap<&'a [&'b str], usize> {
    let mut counts = HashMap::new();
    for run in words.windows(length) {
        *counts.entry(run).or_insert(0) += 1;
    }
    counts
}

fn bleu_counts(answer: &[&str], reference: &[&str]) -> BleuCounts {
    let mut result = BleuCounts {
        answer_words: answer.len(),
        reference_words: reference.len(),
        ..Default::default()
    };
    for length in 1..=LONGEST_RUN {
        let known = count_runs(reference, length);
        result.total[length - 1] = (answer.len() + 1).saturating_sub(length);
        result.shared[length - 1] = (count_runs(answer, length).iter())
            .filter_map(|(run, count)| known.get(run).map(|limit| *count.min(limit)))
            .sum();
    }
    result
}

fn common_words(left: &[&str], right: &[&str]) -> usize {
    let mut row = vec![0; right.len() + 1];
    for word in left {
        let mut corner = 0;
        for j in 0..right.len() {
            let above = row[j + 1];
            row[j + 1] = if *word == right[j] {
                corner + 1
            } else {
                above.max(row[j])
            };
            corner = above;
        }
    }
    row[right.len()]
}

fn edit_distance(left: &[u8], right: &[u8]) -> usize {
    let mut row: Vec<usize> = (0..=right.len()).collect();
    for (i, letter) in left.iter().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for j in 0..right.len() {
            let above = row[j + 1];
            let change = corner + (*letter != right[j]) as usize;
            row[j + 1] = change.min(above.min(row[j]) + 1);
            corner = above;
        }
    }
    row[right.len()]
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
    for pair in &pairs {
        let answer = pair.answer.to_lowercase();
        let reference = pair.reference.to_lowercase();
        let answer_words: Vec<&str> = answer.split_whitespace().collect();
        let reference_words: Vec<&str> = reference.split_whitespace().collect();
        let counts = bleu_counts(&answer_words, &reference_words);
        let common = common_words(&answer_words, &reference_words);
        let edits = edit_distance(answer.as_bytes(), reference.as_bytes());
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

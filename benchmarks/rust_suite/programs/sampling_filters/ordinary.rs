//! Picks the next token for many chat requests, each with its own temperature,
//! repetition penalty, top-k, top-p and min-p.
//!
//! The scores come from a seed, in place of a language model. The filters run in the
//! order that Hugging Face Transformers uses.
use std::collections::HashSet;
use std::time::Instant;

const ROWS: usize = 16;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }

    fn unit(&mut self) -> f64 {
        self.next() as f64 / 2147483647.0
    }
}

#[derive(Clone, Copy)]
struct Settings {
    temperature: f64,
    penalty: f64,
    /// Zero keeps every token.
    top_k: usize,
    top_p: f64,
    min_p: f64,
}

const fn preset(temperature: f64, penalty: f64, top_k: usize, top_p: f64, min_p: f64) -> Settings {
    Settings {
        temperature,
        penalty,
        top_k,
        top_p,
        min_p,
    }
}

const PRESETS: [Settings; 6] = [
    preset(0.7, 1.1, 40, 0.95, 0.0),
    preset(1.0, 1.0, 0, 0.9, 0.0),
    preset(0.8, 1.2, 0, 1.0, 0.05),
    preset(1.2, 1.05, 100, 0.9, 0.02),
    preset(0.3, 1.0, 50, 1.0, 0.0),
    preset(1.5, 1.3, 0, 0.95, 0.1),
];

struct Candidate {
    token: usize,
    score: f64,
    share: f64,
}

struct Request {
    settings: Settings,
    seen: HashSet<usize>,
}

struct Pick {
    token: usize,
    share: f64,
    kept: usize,
}

/// A few tokens score high and most score near zero.
fn make_rows(vocab: usize, rng: &mut Rng) -> Vec<Vec<f64>> {
    let mut score = || {
        let x = rng.unit() * 2.0 - 1.0;
        20.0 * x * x * x
    };
    (0..ROWS)
        .map(|_| (0..vocab).map(|_| score()).collect())
        .collect()
}

/// Tokens that were used before score lower.
fn penalize(scores: &mut [f64], seen: &HashSet<usize>, penalty: f64) {
    for &token in seen {
        if scores[token] > 0.0 {
            scores[token] /= penalty;
        } else {
            scores[token] *= penalty;
        }
    }
}

/// Fills in the share of each candidate. The best candidate comes first.
fn fill_shares(candidates: &mut [Candidate]) {
    let top = candidates[0].score;
    let mut total = 0.0;
    for candidate in candidates.iter_mut() {
        candidate.share = (candidate.score - top).exp();
        total += candidate.share;
    }
    for candidate in candidates {
        candidate.share /= total;
    }
}

/// How many of the best tokens it takes until their shares add up to top_p.
fn nucleus(candidates: &[Candidate], top_p: f64) -> usize {
    let mut before = 0.0;
    for (i, candidate) in candidates.iter().enumerate() {
        if before >= top_p {
            return i;
        }
        before += candidate.share;
    }
    candidates.len()
}

fn choose(scores: &[f64], request: &Request, draw: f64) -> Pick {
    let settings = request.settings;
    let mut adjusted = scores.to_vec();
    if settings.penalty != 1.0 {
        penalize(&mut adjusted, &request.seen, settings.penalty);
    }
    let mut candidates: Vec<Candidate> = adjusted
        .iter()
        .enumerate()
        .map(|(token, score)| Candidate {
            token,
            score: score / settings.temperature,
            share: 0.0,
        })
        .collect();
    candidates.sort_by(|a, b| b.score.total_cmp(&a.score));
    if settings.top_k > 0 {
        candidates.truncate(settings.top_k);
    }
    fill_shares(&mut candidates);
    if settings.top_p < 1.0 {
        candidates.truncate(nucleus(&candidates, settings.top_p));
    }
    if settings.min_p > 0.0 {
        let least = candidates[0].share * settings.min_p;
        candidates.retain(|candidate| candidate.share >= least);
    }
    sample(&candidates, draw)
}

/// Walks down the shares until they pass the drawn number.
fn sample(candidates: &[Candidate], draw: f64) -> Pick {
    let total: f64 = candidates.iter().map(|candidate| candidate.share).sum();
    let mut left = draw * total;
    let picked = candidates.iter().find(|candidate| {
        left -= candidate.share;
        left < 0.0
    });
    let picked = picked.unwrap_or(&candidates[candidates.len() - 1]);
    Pick {
        token: picked.token,
        share: picked.share / total,
        kept: candidates.len(),
    }
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let [count, vocab, steps] = args[..] else {
        panic!("give the requests, the vocabulary size and the steps")
    };
    let mut rng = Rng { state: 6201 };
    let rows = make_rows(vocab, &mut rng);
    let mut requests: Vec<Request> = (0..count)
        .map(|i| Request {
            settings: PRESETS[i % PRESETS.len()],
            seen: HashSet::new(),
        })
        .collect();
    let started = Instant::now();
    let mut checksum = 0;
    let mut kept = 0;
    let mut shares = 0.0;
    for _ in 0..steps {
        for request in &mut requests {
            let row = rng.next() as usize % ROWS;
            let pick = choose(&rows[row], request, rng.unit());
            request.seen.insert(pick.token);
            checksum = (checksum * 31 + pick.token) % 1000000007;
            kept += pick.kept;
            shares += pick.share;
        }
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    println!(
        "sampling_filters requests={count} vocab={vocab} steps={steps} kept={kept} shares={shares:.6} checksum={checksum}"
    );
}

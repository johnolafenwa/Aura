//! Picks the next token for many chat requests, each with its own temperature,
//! repetition penalty, top-k, top-p and min-p.
//!
//! Only tokens that can still be kept are sorted: top-k takes them with a partial
//! selection, and min-p and top-p with a lowest score. Buffers are reused.
use std::time::Instant;

const ROWS: usize = 16;

struct Rng {
    state: u64,
}

impl Rng {
    fn next(&mut self) -> u64 {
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

struct Request {
    settings: Settings,
    seen: Vec<u32>,
}

#[derive(Clone, Copy)]
struct Candidate {
    score: f64,
    token: u32,
}

struct Pick {
    token: u32,
    share: f64,
    kept: usize,
}

#[derive(Default)]
struct Sampler {
    scores: Vec<f64>,
    candidates: Vec<Candidate>,
    shares: Vec<f64>,
}

fn best_first(a: &Candidate, b: &Candidate) -> std::cmp::Ordering {
    b.score.total_cmp(&a.score)
}

fn highest(scores: &[f64]) -> f64 {
    let (chunks, rest) = scores.as_chunks::<8>();
    let mut best = [f64::MIN; 8];
    for chunk in chunks {
        for (best, score) in best.iter_mut().zip(chunk) {
            *best = if *score > *best { *score } else { *best };
        }
    }
    best.iter().chain(rest).copied().fold(f64::MIN, f64::max)
}

impl Sampler {
    /// Collects the tokens with at least this score.
    fn collect(&mut self, lowest: f64) {
        self.candidates.clear();
        for (first, chunk) in self.scores.chunks(16).enumerate() {
            if !chunk
                .iter()
                .fold(false, |any, score| any | (*score >= lowest))
            {
                continue;
            }
            for (i, &score) in chunk.iter().enumerate() {
                if score >= lowest {
                    let token = (first * 16 + i) as u32;
                    self.candidates.push(Candidate { score, token });
                }
            }
        }
    }

    /// Scores stay undivided by the temperature until the shares are worked out.
    fn choose(&mut self, scores: &[f64], request: &Request, draw: f64) -> Pick {
        let settings = request.settings;
        self.scores.clear();
        self.scores.extend_from_slice(scores);
        if settings.penalty != 1.0 {
            for &token in &request.seen {
                let score = &mut self.scores[token as usize];
                *score = if *score > 0.0 {
                    *score / settings.penalty
                } else {
                    *score * settings.penalty
                };
            }
        }
        let top = highest(&self.scores);
        let share = |score: f64| ((score - top) / settings.temperature).exp();
        // The part of the whole that every token below the lowest score can hold.
        let mut total = 0.0;
        if settings.top_k > 0 {
            self.collect_best(settings.top_k, top);
        } else if settings.min_p > 0.0 {
            // A little room is left for rounding, and the exact test comes below.
            self.collect(top + settings.min_p.ln() * settings.temperature - 1e-9);
            if settings.top_p < 1.0 {
                total = self.scores.iter().map(|score| share(*score)).sum();
            }
        } else {
            total = self.scores.iter().map(|score| share(*score)).sum();
            let mut depth = 4.0;
            loop {
                self.collect(top - depth * settings.temperature);
                let held: f64 = self.candidates.iter().map(|c| share(c.score)).sum();
                if held >= settings.top_p * total * 1.000001 || depth > 700.0 {
                    break;
                }
                depth *= 1.5;
            }
        }
        self.candidates.sort_unstable_by(best_first);
        self.shares.clear();
        self.shares
            .extend(self.candidates.iter().map(|c| share(c.score)));
        if total == 0.0 {
            total = self.shares.iter().sum();
        }
        let mut kept = self.shares.len();
        if settings.top_p < 1.0 {
            let mut before = 0.0;
            for (i, share) in self.shares.iter().enumerate() {
                if before >= settings.top_p {
                    kept = i;
                    break;
                }
                before += share / total;
            }
        }
        while self.shares[kept - 1] < settings.min_p {
            kept -= 1;
        }
        let shares = &self.shares[..kept];
        let total: f64 = shares.iter().sum();
        let mut left = draw * total;
        let at = shares.iter().position(|share| {
            left -= share;
            left < 0.0
        });
        let at = at.unwrap_or(kept - 1);
        Pick {
            token: self.candidates[at].token,
            share: shares[at] / total,
            kept,
        }
    }

    /// Collects the best tokens, trying only high scores first.
    fn collect_best(&mut self, count: usize, top: f64) {
        let mut depth = 1.0;
        loop {
            self.collect(top - depth);
            if self.candidates.len() >= count || self.candidates.len() == self.scores.len() {
                break;
            }
            depth *= 2.0;
        }
        if self.candidates.len() > count {
            self.candidates.select_nth_unstable_by(count, best_first);
            self.candidates.truncate(count);
        }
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
    let rows: Vec<f64> = (0..ROWS * vocab)
        .map(|_| {
            let x = rng.unit() * 2.0 - 1.0;
            20.0 * x * x * x
        })
        .collect();
    let mut requests: Vec<Request> = (0..count)
        .map(|i| Request {
            settings: PRESETS[i % PRESETS.len()],
            seen: Vec::with_capacity(steps),
        })
        .collect();
    let started = Instant::now();
    let mut sampler = Sampler::default();
    let mut checksum = 0;
    let mut kept = 0;
    let mut shares = 0.0;
    for _ in 0..steps {
        for request in &mut requests {
            let row = rng.next() as usize % ROWS;
            let scores = &rows[row * vocab..(row + 1) * vocab];
            let pick = sampler.choose(scores, request, rng.unit());
            if !request.seen.contains(&pick.token) {
                request.seen.push(pick.token);
            }
            checksum = (checksum * 31 + pick.token as u64) % 1000000007;
            kept += pick.kept;
            shares += pick.share;
        }
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    println!(
        "sampling_filters requests={count} vocab={vocab} steps={steps} kept={kept} shares={shares:.6} checksum={checksum}"
    );
}

//! Rates chat models from votes on pairs of answers, with an interval for each rating.
//!
//! A drawn vote only adds 1 to the count of its pair and outcome. Random numbers come
//! from eight generators that each skip ahead by eight. The fit goes over each pair once
//! and works on four models at a time.
use std::time::Instant;
use wide::f64x4;

const MODELS: usize = 40;
const ELO_STEP: f64 = 4.0;
const FIT_STEPS: usize = 60;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> usize {
        self.0 = self.0 * 48271 % 2147483647;
        self.0 as usize
    }
}

#[derive(Clone, Copy)]
enum Outcome {
    First,
    Second,
    Tie,
}

#[derive(Clone, Copy)]
struct Vote {
    first: usize,
    second: usize,
    outcome: Outcome,
}

/// Models with a higher number are better, and popular models get more votes.
fn make_votes(count: usize, rng: &mut Rng) -> Vec<Vote> {
    let mut votes = Vec::with_capacity(count);
    while votes.len() < count {
        let first = rng.next() % MODELS;
        let second = rng.next() % (1 + rng.next() % MODELS);
        if first == second {
            continue;
        }
        let draw = (rng.next() % 100) as i64;
        let lead = first as i64 - second as i64;
        let outcome = if draw < 40 + lead {
            Outcome::First
        } else if draw >= 60 + lead.div_euclid(2) {
            Outcome::Second
        } else {
            Outcome::Tie
        };
        votes.push(Vote {
            first,
            second,
            outcome,
        });
    }
    votes
}

/// The points that the first model gets. The second gets the rest of 1.
fn points(outcome: Outcome) -> f64 {
    match outcome {
        Outcome::First => 1.0,
        Outcome::Second => 0.0,
        Outcome::Tie => 0.5,
    }
}

fn elo_ratings(votes: &[Vote]) -> Vec<f64> {
    let mut ratings = vec![1000.0; MODELS];
    for vote in votes {
        let gap: f64 = ratings[vote.second] - ratings[vote.first];
        let expected = 1.0 / (1.0 + (gap * (std::f64::consts::LN_10 / 400.0)).exp());
        let change = ELO_STEP * (points(vote.outcome) - expected);
        ratings[vote.first] += change;
        ratings[vote.second] -= change;
    }
    ratings
}

const LANES: usize = 8;
const BLOCKS: usize = MODELS / 4;
const MODULUS: u64 = 2147483647;

/// How often each pair met with each outcome, at (first * MODELS + second) * 3 + outcome.
type Counts = [u32; MODELS * MODELS * 3];

fn code(vote: &Vote) -> u16 {
    ((vote.first * MODELS + vote.second) * 3 + vote.outcome as usize) as u16
}

/// Finds the strengths under which each model would win as often as it did.
fn fit(counts: &Counts) -> [f64; MODELS] {
    // The votes of a pair are kept at the lower of the two models.
    let mut games = [[0.0; MODELS]; MODELS];
    let mut wins = [0.05 * (MODELS - 1) as f64; MODELS];
    for first in 0..MODELS {
        for second in 0..MODELS {
            let at = (first * MODELS + second) * 3;
            let [won, lost, tied] = [counts[at], counts[at + 1], counts[at + 2]].map(f64::from);
            games[first.min(second)][first.max(second)] += won + lost + tied;
            wins[first] += won + 0.5 * tied;
            wins[second] += lost + 0.5 * tied;
        }
        for value in &mut games[first][first + 1..] {
            *value += 0.1;
        }
    }
    let games = games.map(|row| pack(&row));
    let wins = pack(&wins);
    let mut strength = [f64x4::splat(1.0); BLOCKS];
    for _ in 0..FIT_STEPS {
        let single = unpack(&strength);
        let mut expected = [f64x4::ZERO; BLOCKS];
        let mut own = [0.0; MODELS];
        for (i, row) in games.iter().enumerate() {
            let this = f64x4::splat(single[i]);
            let mut sum = f64x4::ZERO;
            for block in i / 4..BLOCKS {
                let part = row[block] / (this + strength[block]);
                sum += part;
                expected[block] += part;
            }
            own[i] = sum.reduce_add();
        }
        let own = pack(&own);
        let mut total = f64x4::ZERO;
        for block in 0..BLOCKS {
            strength[block] = wins[block] / (expected[block] + own[block]);
            total += strength[block];
        }
        let scale = f64x4::splat(MODELS as f64 / total.reduce_add());
        for value in &mut strength {
            *value *= scale;
        }
    }
    let ratings = unpack(&strength).map(|value| value.log10() * 400.0);
    let middle = ratings.iter().sum::<f64>() / MODELS as f64;
    ratings.map(|value| value - middle + 1000.0)
}

fn pack(values: &[f64; MODELS]) -> [f64x4; BLOCKS] {
    std::array::from_fn(|i| f64x4::from([0, 1, 2, 3].map(|lane| values[i * 4 + lane])))
}

fn unpack(blocks: &[f64x4; BLOCKS]) -> [f64; MODELS] {
    let blocks = blocks.map(|block| block.to_array());
    std::array::from_fn(|i| blocks[i / 4][i % 4])
}

struct Interval {
    low: f64,
    high: f64,
}

/// Draws `votes.len()` votes for each round, in the order one generator would.
struct Draws {
    states: [u64; LANES],
    used: usize,
    /// 2^64 / votes, rounded up, to find remainders without a division.
    inverse: u64,
}

impl Draws {
    fn new(rng: &mut Rng, votes: usize) -> Draws {
        Draws {
            states: std::array::from_fn(|_| rng.next() as u64),
            used: 0,
            inverse: u64::MAX / votes as u64 + 1,
        }
    }

    fn pick(&self, lane: usize, votes: &[u16]) -> usize {
        let part = self.inverse.wrapping_mul(self.states[lane]);
        let at = (u128::from(part) * votes.len() as u128) >> 64;
        usize::from(votes[at as usize])
    }

    fn advance(&mut self) {
        // 48271 to the power of LANES.
        const SKIP: u64 = {
            let mut power = 1;
            let mut i = 0;
            while i < LANES {
                power = power * 48271 % MODULUS;
                i += 1;
            }
            power
        };
        for state in &mut self.states {
            let product = *state * SKIP;
            let folded = (product & MODULUS) + (product >> 31);
            *state = if folded >= MODULUS {
                folded - MODULUS
            } else {
                folded
            };
        }
    }

    fn count(&mut self, votes: &[u16], counts: &mut Counts) {
        let mut left = votes.len();
        while left > 0 {
            if self.used == 0 && left >= LANES {
                for lane in 0..LANES {
                    counts[self.pick(lane, votes)] += 1;
                }
                self.advance();
                left -= LANES;
                continue;
            }
            counts[self.pick(self.used, votes)] += 1;
            self.used += 1;
            left -= 1;
            if self.used == LANES {
                self.advance();
                self.used = 0;
            }
        }
    }
}

/// The range that holds the middle 95 percent of the ratings of each model.
fn intervals(votes: &[u16], rounds: usize, rng: &mut Rng) -> Vec<Interval> {
    let mut samples = vec![Vec::new(); MODELS];
    let mut draws = Draws::new(rng, votes.len());
    let mut counts = [0; MODELS * MODELS * 3];
    for _ in 0..rounds {
        counts.fill(0);
        draws.count(votes, &mut counts);
        for (sample, rating) in samples.iter_mut().zip(fit(&counts)) {
            sample.push(rating);
        }
    }
    let cut = rounds * 25 / 1000;
    samples
        .iter_mut()
        .map(|sample| {
            sample.sort_unstable_by(f64::total_cmp);
            Interval {
                low: sample[cut],
                high: sample[rounds - 1 - cut],
            }
        })
        .collect()
}

/// One more than the number of models that are better beyond doubt.
fn place(model: usize, found: &[Interval]) -> u64 {
    let better = found.iter().filter(|other| other.low > found[model].high);
    better.count() as u64 + 1
}

fn hundredths(value: f64) -> u64 {
    (value * 100.0 + 0.5).floor() as u64
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|a| a.parse().unwrap())
        .collect();
    let (count, rounds) = (args[0], args[1]);
    let mut rng = Rng(397);
    let votes = make_votes(count, &mut rng);
    let started = Instant::now();
    let elo = elo_ratings(&votes);
    let codes: Vec<u16> = votes.iter().map(code).collect();
    let mut counts = [0; MODELS * MODELS * 3];
    for &code in &codes {
        counts[usize::from(code)] += 1;
    }
    let ratings = fit(&counts);
    let found = intervals(&codes, rounds, &mut rng);
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let mut best = 0;
    let mut widest = 0.0f64;
    let (mut shared, mut checksum) = (0, 0);
    for model in 0..MODELS {
        if ratings[model] > ratings[best] {
            best = model;
        }
        let Interval { low, high } = found[model];
        widest = widest.max(high - low);
        let rank = place(model, &found);
        shared += u64::from(rank == 1);
        for value in [elo[model], ratings[model], low, high] {
            checksum = (checksum * 31 + hundredths(value)) % 1000000007;
        }
        checksum = (checksum * 31 + rank) % 1000000007;
    }
    println!(
        "arena_ratings votes={count} rounds={rounds} best={best} rating={:.2} elo={:.2} widest={widest:.2} first_place={shared} checksum={checksum}",
        ratings[best], elo[best]
    );
}

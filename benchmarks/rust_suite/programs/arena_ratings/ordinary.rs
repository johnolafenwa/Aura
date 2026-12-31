//! Rates chat models from votes on pairs of answers, with an interval for each rating.
//!
//! Elo ratings go through the votes in order. Bradley-Terry ratings are fitted to all
//! votes at once. The interval comes from fitting them again to votes drawn at random
//! from the real ones, many times over.
use std::time::Instant;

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
        let expected = 1.0 / (1.0 + 10f64.powf(gap / 400.0));
        let change = ELO_STEP * (points(vote.outcome) - expected);
        ratings[vote.first] += change;
        ratings[vote.second] -= change;
    }
    ratings
}

struct Table {
    /// Votes between each two models.
    games: Vec<Vec<f64>>,
    wins: Vec<f64>,
}

impl Table {
    /// Every pair starts with a tenth of a tie, so that no rating runs off to infinity.
    fn new() -> Table {
        let mut games = vec![vec![0.1; MODELS]; MODELS];
        for (i, row) in games.iter_mut().enumerate() {
            row[i] = 0.0;
        }
        Table {
            games,
            wins: vec![0.05 * (MODELS - 1) as f64; MODELS],
        }
    }

    fn add(&mut self, vote: &Vote) {
        self.games[vote.first][vote.second] += 1.0;
        self.games[vote.second][vote.first] += 1.0;
        let score = points(vote.outcome);
        self.wins[vote.first] += score;
        self.wins[vote.second] += 1.0 - score;
    }
}

fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len() as f64
}

/// Finds the strengths under which each model would win as often as it did.
fn fit(table: &Table) -> Vec<f64> {
    let mut strength = vec![1.0; MODELS];
    for _ in 0..FIT_STEPS {
        let mut next: Vec<f64> = (0..MODELS)
            .map(|i| {
                let expected: f64 = table.games[i]
                    .iter()
                    .zip(&strength)
                    .map(|(games, other)| games / (strength[i] + other))
                    .sum();
                table.wins[i] / expected
            })
            .collect();
        let middle = mean(&next);
        next.iter_mut().for_each(|value| *value /= middle);
        strength = next;
    }
    let ratings: Vec<f64> = strength.iter().map(|value| value.log10() * 400.0).collect();
    let middle = mean(&ratings);
    ratings
        .iter()
        .map(|value| value - middle + 1000.0)
        .collect()
}

struct Interval {
    low: f64,
    high: f64,
}

/// The range that holds the middle 95 percent of the ratings of each model.
fn intervals(votes: &[Vote], rounds: usize, rng: &mut Rng) -> Vec<Interval> {
    let mut samples = vec![Vec::new(); MODELS];
    for _ in 0..rounds {
        let mut table = Table::new();
        for _ in 0..votes.len() {
            table.add(&votes[rng.next() % votes.len()]);
        }
        for (sample, rating) in samples.iter_mut().zip(fit(&table)) {
            sample.push(rating);
        }
    }
    let cut = rounds * 25 / 1000;
    samples
        .iter_mut()
        .map(|sample| {
            sample.sort_by(f64::total_cmp);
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
    let mut table = Table::new();
    for vote in &votes {
        table.add(vote);
    }
    let ratings = fit(&table);
    let found = intervals(&votes, rounds, &mut rng);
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

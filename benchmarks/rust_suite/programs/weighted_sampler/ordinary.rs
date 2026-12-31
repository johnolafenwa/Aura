//! Draws training examples by weight, so that rare classes and hard examples come up more.
//!
//! The alias method turns the weights into a table that gives a draw in constant time. After
//! each epoch the weights move towards the loss of each example, and the table is made again.

const CLASSES: usize = 8;
const BATCH: usize = 64;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state as usize
    }

    /// A number from 0 up to 1.
    fn fraction(&mut self) -> f64 {
        self.next() as f64 / 2147483647.0
    }
}

struct AliasTable {
    chances: Vec<f64>,
    aliases: Vec<usize>,
}

impl AliasTable {
    /// Pairs each place that has too little weight with one that has too much.
    fn new(weights: &[f64]) -> AliasTable {
        let count = weights.len();
        let scale = count as f64 / weights.iter().sum::<f64>();
        let mut chances: Vec<f64> = weights.iter().map(|weight| weight * scale).collect();
        let mut aliases: Vec<usize> = (0..count).collect();
        let (mut small, mut large): (Vec<usize>, Vec<usize>) =
            (0..count).partition(|&i| chances[i] < 1.0);
        while !small.is_empty() && !large.is_empty() {
            let poor = small.pop().unwrap();
            let rich = large.pop().unwrap();
            aliases[poor] = rich;
            chances[rich] -= 1.0 - chances[poor];
            if chances[rich] < 1.0 {
                small.push(rich);
            } else {
                large.push(rich);
            }
        }
        // What is left differs from 1 only by rounding.
        for i in small.into_iter().chain(large) {
            chances[i] = 1.0;
        }
        AliasTable { chances, aliases }
    }

    /// Takes a place at random, and moves to its alias when the coin says so.
    fn draw(&self, rng: &mut Rng) -> usize {
        let place = rng.next() % self.chances.len();
        if rng.fraction() < self.chances[place] {
            place
        } else {
            self.aliases[place]
        }
    }
}

/// Class 0 has most of the examples and the last class has few.
fn make_labels(count: usize, rng: &mut Rng) -> Vec<usize> {
    (0..count)
        .map(|_| {
            let label = rng.next();
            label % (1 + rng.next() % CLASSES)
        })
        .collect()
}

/// Every class gets the same total weight.
fn balanced_weights(labels: &[usize]) -> Vec<f64> {
    let mut counts = [0; CLASSES];
    for &label in labels {
        counts[label] += 1;
    }
    labels
        .iter()
        .map(|&label| 1.0 / counts[label] as f64)
        .collect()
}

#[derive(Default)]
struct Totals {
    draws: usize,
    repeats: usize,
    checksum: usize,
    class_draws: [usize; CLASSES],
}

/// Draws one epoch in batches and counts how often each example came up.
fn run_epoch(
    table: &AliasTable,
    labels: &[usize],
    rng: &mut Rng,
    totals: &mut Totals,
) -> Vec<usize> {
    let mut seen = vec![0; labels.len()];
    let mut batch = Vec::new();
    for _ in 0..labels.len() {
        batch.push(table.draw(rng));
        if batch.len() == BATCH {
            batch.sort();
            for (place, &example) in batch.iter().enumerate() {
                seen[example] += 1;
                totals.class_draws[labels[example]] += 1;
                totals.checksum = (totals.checksum * 31 + example) % 1000000007;
                if place > 0 && batch[place - 1] == example {
                    totals.repeats += 1;
                }
            }
            totals.draws += BATCH;
            batch.clear();
        }
    }
    seen
}

/// The loss falls each time that an example is seen, and later classes are harder.
fn update_weights(weights: &mut [f64], labels: &[usize], seen: &[usize]) {
    let count = weights.len() as f64;
    for ((weight, &label), &seen) in weights.iter_mut().zip(labels).zip(seen) {
        let loss = (1 + label) as f64 / (1 + seen) as f64;
        *weight = 0.5 * *weight + 0.5 * loss / count;
    }
}

fn main() {
    let count = std::env::args().nth(1).unwrap().parse().unwrap();
    let epochs: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 310 };
    let labels = make_labels(count, &mut rng);
    let mut weights = balanced_weights(&labels);
    let mut totals = Totals::default();
    let mut unseen = 0;
    for _ in 0..epochs {
        let table = AliasTable::new(&weights);
        let seen = run_epoch(&table, &labels, &mut rng, &mut totals);
        unseen += seen.iter().filter(|&&times| times == 0).count();
        update_weights(&mut weights, &labels, &seen);
    }
    println!(
        "weighted_sampler examples={count} draws={} unseen={unseen} repeats={} least={} most={} weight={:.6} checksum={}",
        totals.draws,
        totals.repeats,
        totals.class_draws.iter().min().unwrap(),
        totals.class_draws.iter().max().unwrap(),
        weights.iter().sum::<f64>(),
        totals.checksum
    );
}

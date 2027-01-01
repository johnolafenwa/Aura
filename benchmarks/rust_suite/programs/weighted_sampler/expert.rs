//! Draws training examples by weight, so that rare classes and hard examples come up more.
//!
//! Keeps the chance and alias of a place together in 16 bytes, so that a draw reads
//! one line of memory, and makes all random numbers of a batch before it reads the table.

const CLASSES: usize = 8;
const BATCH: usize = 64;

struct Rng {
    state: u64,
}

impl Rng {
    #[inline]
    fn next(&mut self) -> u64 {
        let product = self.state * 48271;
        let folded = (product & 0x7fffffff) + (product >> 31);
        self.state = if folded >= 0x7fffffff {
            folded - 0x7fffffff
        } else {
            folded
        };
        self.state
    }
}

#[derive(Clone, Copy)]
struct Place {
    chance: f64,
    alias: u32,
}

/// The lists of places with too little and too much weight share one block of memory, from
/// its two ends.
fn build_table(weights: &[f64], table: &mut Vec<Place>, waiting: &mut [u32]) {
    let count = weights.len();
    let scale = count as f64 / weights.iter().sum::<f64>();
    table.clear();
    table.extend(weights.iter().zip(0..).map(|(weight, alias)| Place {
        chance: weight * scale,
        alias,
    }));
    let (mut small, mut large) = (0, count);
    for (i, place) in table.iter().enumerate() {
        if place.chance < 1.0 {
            waiting[small] = i as u32;
            small += 1;
        } else {
            large -= 1;
            waiting[large] = i as u32;
        }
    }
    let mut rich = None;
    while small > 0 {
        let at = match rich {
            Some(at) => at,
            None if large < count => {
                large += 1;
                waiting[large - 1]
            }
            None => break,
        };
        small -= 1;
        let poor = waiting[small] as usize;
        table[poor].alias = at;
        let left = table[at as usize].chance - (1.0 - table[poor].chance);
        table[at as usize].chance = left;
        if left < 1.0 {
            waiting[small] = at;
            small += 1;
            rich = None;
        } else {
            rich = Some(at);
        }
    }
    let rest = waiting[..small].iter().chain(&waiting[large..]);
    for &i in rest.chain(rich.as_ref()) {
        table[i as usize].chance = 1.0;
    }
}

#[derive(Default)]
struct Totals {
    draws: usize,
    repeats: usize,
    checksum: u64,
    class_draws: [usize; CLASSES],
}

/// An example's class and how often it came up.
#[derive(Clone, Copy)]
struct Example {
    label: u16,
    seen: u16,
}

fn run_epoch(table: &[Place], examples: &mut [Example], rng: &mut Rng, totals: &mut Totals) {
    let count = table.len() as u64;
    let mut picks = [(0u32, 0.0f64); BATCH];
    let mut batch = [0u32; BATCH];
    for _ in 0..table.len() / BATCH {
        for pick in &mut picks {
            let place = rng.next() % count;
            *pick = (place as u32, rng.next() as f64 / 2147483647.0);
        }
        for (example, (at, coin)) in batch.iter_mut().zip(picks) {
            let place = table[at as usize];
            *example = if coin < place.chance { at } else { place.alias };
        }
        batch.sort_unstable();
        let mut before = u32::MAX;
        for &example in &batch {
            let known = &mut examples[example as usize];
            known.seen += 1;
            totals.class_draws[known.label as usize] += 1;
            totals.checksum = (totals.checksum * 31 + example as u64) % 1000000007;
            totals.repeats += (example == before) as usize;
            before = example;
        }
        totals.draws += BATCH;
    }
    for _ in 0..table.len() % BATCH * 2 {
        rng.next();
    }
}

fn main() {
    let count = std::env::args().nth(1).unwrap().parse().unwrap();
    let epochs: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 310 };
    let mut counts = [0; CLASSES];
    let mut examples: Vec<Example> = (0..count)
        .map(|_| {
            let label = rng.next();
            let label = label % (1 + rng.next() % CLASSES as u64);
            counts[label as usize] += 1;
            Example {
                label: label as u16,
                seen: 0,
            }
        })
        .collect();
    let balanced = counts.map(|count| 1.0 / count as f64);
    let mut weights: Vec<f64> = examples
        .iter()
        .map(|example| balanced[example.label as usize])
        .collect();
    let mut totals = Totals::default();
    let mut unseen = 0;
    let mut table = Vec::with_capacity(count);
    let mut waiting = vec![0; count];
    for _ in 0..epochs {
        build_table(&weights, &mut table, &mut waiting);
        run_epoch(&table, &mut examples, &mut rng, &mut totals);
        for (weight, example) in weights.iter_mut().zip(&mut examples) {
            unseen += (example.seen == 0) as usize;
            let loss = (1 + example.label) as f64 / (1 + example.seen) as f64;
            *weight = 0.5 * *weight + 0.5 * loss / count as f64;
            example.seen = 0;
        }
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

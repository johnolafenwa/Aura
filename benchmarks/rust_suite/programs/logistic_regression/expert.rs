//! Learns which advertisements people click with logistic regression. Each view has a few
//! of many thousand features, so only those are stored and only their weights change.
//!
//! A feature and its amount are next to each other in eight bytes. The rank of a chance
//! comes from a radix sort of its bits.
use std::time::Instant;

const BATCH: usize = 256;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }

    /// A number from 0 to 1.
    fn unit(&mut self) -> f64 {
        self.next() as f64 / 2147483647.0
    }
}

struct Views {
    entries: Vec<(u32, f32)>,
    starts: Vec<u32>,
    clicked: Vec<bool>,
}

impl Views {
    fn new(count: usize, features: usize, rng: &mut Rng) -> Views {
        let truth: Vec<f64> = (0..features).map(|_| rng.unit() * 3.0 - 1.5).collect();
        let mut views = Views {
            entries: Vec::with_capacity(count * 20),
            starts: vec![0],
            clicked: Vec::with_capacity(count),
        };
        for _ in 0..count {
            let mut score = rng.unit() - 0.5;
            for _ in 0..5 + rng.next() % 30 {
                let limit = 1 + rng.next() as usize % features;
                let feature = rng.next() as usize % limit;
                let amount = (0.5 + rng.unit()) as f32;
                views.entries.push((feature as u32, amount));
                score += truth[feature] * amount as f64;
            }
            views.starts.push(views.entries.len() as u32);
            views.clicked.push(score > 0.0);
        }
        views
    }

    #[inline(always)]
    fn view(&self, number: usize) -> &[(u32, f32)] {
        &self.entries[self.starts[number] as usize..self.starts[number + 1] as usize]
    }
}

/// Four sums at once, so that no sum waits for the one before it.
#[inline(always)]
fn score(weights: &[f32], bias: f32, view: &[(u32, f32)]) -> f32 {
    let mut sums = [0.0; 4];
    let (chunks, rest) = view.as_chunks::<4>();
    for chunk in chunks {
        for (sum, (feature, amount)) in sums.iter_mut().zip(chunk) {
            *sum += weights[*feature as usize] * amount;
        }
    }
    for (feature, amount) in rest {
        sums[0] += weights[*feature as usize] * amount;
    }
    bias + (sums[0] + sums[1]) + (sums[2] + sums[3])
}

fn chance(score: f32) -> f32 {
    1.0 / (1.0 + (-score).exp())
}

/// Sorts chances from 0 to 1, each with its click in the lowest bit.
fn sort(keys: &mut Vec<u32>) {
    let mut other = vec![0; keys.len()];
    for shift in [0, 11, 22] {
        let mut places = [0usize; 2048];
        for key in keys.iter() {
            places[(key >> shift & 2047) as usize] += 1;
        }
        let mut next = 0;
        for place in &mut places {
            next += std::mem::replace(place, next);
        }
        for &key in keys.iter() {
            let place = &mut places[(key >> shift & 2047) as usize];
            other[*place] = key;
            *place += 1;
        }
        std::mem::swap(keys, &mut other);
    }
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (count, features, epochs) = (args[0], args[1], args[2]);
    let mut rng = Rng { state: 19013 };
    let views = Views::new(count, features, &mut rng);
    let mut weights = vec![0.0f32; features];
    let mut bias = 0.0f32;
    let started = Instant::now();
    let mut errors = [0.0f32; BATCH];
    for epoch in 0..epochs {
        let speed = (2.0 / (1.0 + 0.2 * epoch as f64)) as f32;
        for first in (0..count).step_by(BATCH) {
            let last = (first + BATCH).min(count);
            for (i, error) in (first..last).zip(&mut errors) {
                let clicked = views.clicked[i] as u8 as f32;
                *error = chance(score(&weights, bias, views.view(i))) - clicked;
            }
            let step = speed / (last - first) as f32;
            for (i, error) in (first..last).zip(&errors) {
                let change = error * step;
                bias -= change;
                for (feature, amount) in views.view(i) {
                    weights[*feature as usize] -= change * amount;
                }
            }
        }
    }
    let (mut loss, mut right) = (0.0, 0);
    let mut keys = Vec::with_capacity(count);
    for (i, &clicked) in views.clicked.iter().enumerate() {
        let chance = chance(score(&weights, bias, views.view(i)));
        let likely = if clicked { chance } else { 1.0 - chance };
        loss -= (likely as f64).max(0.0000001).ln();
        right += (clicked == (chance > 0.5)) as usize;
        keys.push(chance.to_bits() << 1 | clicked as u32);
    }
    sort(&mut keys);
    let (mut clicks, mut ordered) = (0, 0);
    for key in keys.iter().rev() {
        if key & 1 == 1 {
            clicks += 1;
        } else {
            ordered += clicks;
        }
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let size: f64 = weights
        .iter()
        .map(|&weight| weight as f64 * weight as f64)
        .sum();
    println!(
        "logistic_regression views={count} features={features} epochs={epochs} stored={} loss={:.5} right={right} area={:.5} size={size:.3}",
        views.entries.len(),
        loss / count as f64,
        ordered as f64 / (clicks * (count - clicks)) as f64
    );
}

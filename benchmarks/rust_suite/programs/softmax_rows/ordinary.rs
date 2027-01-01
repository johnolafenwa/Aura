//! Finds the temperature that makes a model's scores fit the right answers best, with
//! a stable softmax and log-softmax over every row of scores.
use ndarray::{Array2, Axis};
use std::time::Instant;

const TEMPERATURES: [f64; 6] = [0.5, 0.8, 1.0, 1.3, 1.7, 2.2];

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

struct Batch {
    logits: Array2<f32>,
    targets: Vec<usize>,
}

/// Every row has its own level, so that exp of a raw score would overflow. The right
/// answer of most rows has a raised score.
fn make_batch(rows: usize, columns: usize, rng: &mut Rng) -> Batch {
    let mut logits = Vec::with_capacity(rows * columns);
    let mut targets = Vec::new();
    for row in 0..rows {
        let level = rng.unit() * 400.0 - 200.0;
        for _ in 0..columns {
            logits.push((level + rng.unit() * 9.0) as f32);
        }
        let target = rng.next() as usize % columns;
        if rng.next() % 4 != 0 {
            logits[row * columns + target] += 8.0;
        }
        targets.push(target);
    }
    Batch {
        logits: Array2::from_shape_vec((rows, columns), logits).unwrap(),
        targets,
    }
}

/// Softmax and log-softmax.
fn softmax(logits: &Array2<f32>) -> (Array2<f32>, Array2<f32>) {
    let largest = logits.map_axis(Axis(1), |row| row.fold(f32::NEG_INFINITY, |a, &b| a.max(b)));
    let shifted = logits - &largest.insert_axis(Axis(1));
    let weights = shifted.exp();
    let totals = weights.sum_axis(Axis(1)).insert_axis(Axis(1));
    let logs = shifted - totals.ln();
    (weights / &totals, logs)
}

struct Fit {
    temperature: f64,
    loss: f64,
    entropy: f64,
    sure: usize,
}

/// The mean loss of the right answers, the mean entropy, and how many rows give one
/// answer more than half of the chance.
fn measure(batch: &Batch, temperature: f64) -> Fit {
    let rows = batch.targets.len();
    let (chances, logs) = softmax(&(&batch.logits * (1.0 / temperature) as f32));
    let loss: f64 = batch
        .targets
        .iter()
        .enumerate()
        .map(|(row, &target)| -logs[[row, target]] as f64)
        .sum();
    let entropy = (&chances * &logs).sum_axis(Axis(1));
    Fit {
        temperature,
        loss: loss / rows as f64,
        entropy: -entropy.iter().map(|&value| value as f64).sum::<f64>() / rows as f64,
        sure: chances
            .rows()
            .into_iter()
            .filter(|row| row.iter().any(|&chance| chance > 0.5))
            .count(),
    }
}

fn main() {
    let rows: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let columns: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 1009 };
    let batch = make_batch(rows, columns, &mut rng);
    let started = Instant::now();
    let fits = TEMPERATURES.map(|temperature| measure(&batch, temperature));
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let best = fits
        .iter()
        .min_by(|a, b| a.loss.total_cmp(&b.loss))
        .unwrap();
    println!(
        "softmax_rows rows={rows} columns={columns} best={:.1} loss={:.4} losses={:.3} entropy={:.3} sure={}",
        best.temperature,
        best.loss,
        fits.iter().map(|fit| fit.loss).sum::<f64>(),
        fits.iter().map(|fit| fit.entropy).sum::<f64>(),
        fits.iter().map(|fit| fit.sure).sum::<usize>()
    );
}

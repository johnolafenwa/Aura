//! Finds the loss of a classifier's scores and its slope for every score, then moves the
//! scores down the slope, as the last step of training does.
//!
//! A row is read once in lanes for its largest score and its weights, and once more to
//! find the slope and move the scores. Nothing but one row of weights is stored.
use multiversion::multiversion;
use std::time::Instant;

const SMOOTHING: f32 = 0.1;
const LANES: usize = 16;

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

fn make_batch(rows: usize, classes: usize, rng: &mut Rng) -> (Vec<f32>, Vec<i32>) {
    let mut logits = Vec::with_capacity(rows * classes);
    let mut targets = Vec::with_capacity(rows);
    for row in 0..rows {
        logits.extend((0..classes).map(|_| (rng.unit() * 10.0 - 5.0) as f32));
        let target = rng.next() as usize % classes;
        if rng.next() % 8 == 0 {
            targets.push(-1);
        } else {
            logits[row * classes + target] += 4.0;
            targets.push(target as i32);
        }
    }
    (logits, targets)
}

/// exp for x <= 80, with the polynomial from Cephes. It has no branch, so that loops
/// over it turn into vector code.
#[inline(always)]
fn exp(x: f32) -> f32 {
    let x = x.max(-87.0);
    let shifted = x * std::f32::consts::LOG2_E + 12582912.0;
    let n = shifted - 12582912.0;
    let r = x - n * 0.693_359_4 + n * 2.121_944_4e-4;
    let p = 1.987_569_1e-4;
    let p = p * r + 1.398_199_9e-3;
    let p = p * r + 8.333_452e-3;
    let p = p * r + 4.166_579_6e-2;
    let p = p * r + 1.666_666_5e-1;
    let p = p * r + 0.5;
    let y = p * r * r + r + 1.0;
    y * f32::from_bits(shifted.to_bits().wrapping_sub(0x4b40_0000 - 127) << 23)
}

#[inline(always)]
fn largest(row: &[f32]) -> f32 {
    let mut lanes = [f32::NEG_INFINITY; LANES];
    let (chunks, rest) = row.as_chunks::<LANES>();
    for chunk in chunks {
        for (lane, &value) in lanes.iter_mut().zip(chunk) {
            *lane = if value > *lane { value } else { *lane };
        }
    }
    lanes.iter().chain(rest).fold(f32::MIN, |a, &b| a.max(b))
}

/// One round. Returns the loss, how many rows are right, and the size of the slope.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn round(logits: &mut [f32], targets: &[i32], weights: &mut [f32]) -> (f64, usize, f64) {
    let classes = weights.len();
    let used = targets.iter().filter(|target| **target >= 0).count();
    let share = 1.0 / used as f32;
    let even = SMOOTHING / classes as f32;
    let speed = 2.0 * targets.len() as f32;
    let (mut loss, mut right, mut square) = (0.0, 0, 0.0);
    for (row, &target) in logits.chunks_exact_mut(classes).zip(targets) {
        if target < 0 {
            continue;
        }
        let target = target as usize;
        let top = largest(row);
        // A tie goes to the first of the largest scores.
        if row[target] == top && !row[..target].contains(&top) {
            right += 1;
        }
        let mut totals = [0.0f32; LANES];
        let mut sums = [0.0f32; LANES];
        for (row, weights) in row.chunks(LANES).zip(weights.chunks_mut(LANES)) {
            for lane in 0..row.len() {
                let shifted = row[lane] - top;
                weights[lane] = exp(shifted);
                totals[lane] += weights[lane];
                sums[lane] += shifted;
            }
        }
        let total: f32 = totals.iter().sum();
        let log_total = total.ln();
        let own = log_total - (row[target] - top);
        let average = log_total - sums.iter().sum::<f32>() / classes as f32;
        loss += ((1.0 - SMOOTHING) * own + SMOOTHING * average) as f64;
        weights[target] -= (1.0 - SMOOTHING) * total;
        let factor = 1.0 / total;
        let mut squares = [0.0f32; LANES];
        for (row, weights) in row.chunks_mut(LANES).zip(weights.chunks(LANES)) {
            for lane in 0..row.len() {
                let slope = (weights[lane] * factor - even) * share;
                squares[lane] += slope * slope;
                row[lane] -= slope * speed;
            }
        }
        square += squares.iter().sum::<f32>() as f64;
    }
    (loss / used as f64, right, square.sqrt())
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (rows, classes, rounds) = (args[0], args[1], args[2]);
    let mut rng = Rng { state: 10007 };
    let (mut logits, targets) = make_batch(rows, classes, &mut rng);
    let started = Instant::now();
    let mut weights = vec![0.0; classes];
    let (mut first, mut last, mut right, mut size) = (0.0, 0.0, 0, 0.0);
    for at in 0..rounds {
        let hits;
        (last, hits, size) = round(&mut logits, &targets, &mut weights);
        right += hits;
        if at == 0 {
            first = last;
        }
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let square: f64 = logits.iter().map(|value| (value * value) as f64).sum();
    println!(
        "cross_entropy rows={rows} classes={classes} rounds={rounds} first={first:.4} last={last:.4} right={right} slope={size:.6} square={:.4}",
        square / logits.len() as f64
    );
}

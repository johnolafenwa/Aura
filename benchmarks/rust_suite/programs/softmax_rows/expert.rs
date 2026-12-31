//! Finds the temperature that makes a model's scores fit the right answers best, with
//! a stable softmax and log-softmax over every row of scores.
//!
//! Each row is read twice in lanes and nothing is stored: the entropy is
//! log(total) - sum(weight * shifted) / total.
use multiversion::multiversion;
use std::time::Instant;

const TEMPERATURES: [f64; 6] = [0.5, 0.8, 1.0, 1.3, 1.7, 2.2];
const LANES: usize = 16;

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

fn make_batch(rows: usize, columns: usize, rng: &mut Rng) -> (Vec<f32>, Vec<usize>) {
    let mut logits = Vec::with_capacity(rows * columns);
    let mut targets = Vec::with_capacity(rows);
    for row in 0..rows {
        let level = rng.unit() * 400.0 - 200.0;
        logits.extend((0..columns).map(|_| (level + rng.unit() * 9.0) as f32));
        let target = rng.next() as usize % columns;
        if rng.next() % 4 != 0 {
            logits[row * columns + target] += 8.0;
        }
        targets.push(target);
    }
    (logits, targets)
}

/// exp for x <= 0, with the polynomial from Cephes. It has no branch, so that loops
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

/// The sums of weight and weight * shifted.
#[inline(always)]
fn totals(row: &[f32], top: f32, scale: f32) -> (f32, f32) {
    let mut weights = [0.0f32; LANES];
    let mut products = [0.0f32; LANES];
    let (chunks, rest) = row.as_chunks::<LANES>();
    for chunk in chunks {
        for lane in 0..LANES {
            let shifted = chunk[lane] * scale - top;
            let weight = exp(shifted);
            weights[lane] += weight;
            products[lane] += weight * shifted;
        }
    }
    for (lane, value) in rest.iter().enumerate() {
        let shifted = value * scale - top;
        let weight = exp(shifted);
        weights[lane] += weight;
        products[lane] += weight * shifted;
    }
    (weights.iter().sum(), products.iter().sum())
}

/// The mean loss, the mean entropy and the number of sure rows.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn measure(logits: &[f32], targets: &[usize], temperature: f64) -> (f64, f64, usize) {
    let columns = logits.len() / targets.len();
    let scale = (1.0 / temperature) as f32;
    let (mut loss, mut entropy, mut sure) = (0.0, 0.0, 0);
    for (row, &target) in logits.chunks_exact(columns).zip(targets) {
        let top = largest(row) * scale;
        let (total, product) = totals(row, top, scale);
        let log = total.ln();
        loss += (log - (row[target] * scale - top)) as f64;
        entropy += (log - product / total) as f64;
        sure += (1.0 / total > 0.5) as usize;
    }
    let rows = targets.len() as f64;
    (loss / rows, entropy / rows, sure)
}

fn main() {
    let rows: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let columns: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 1009 };
    let (logits, targets) = make_batch(rows, columns, &mut rng);
    let started = Instant::now();
    let fits = TEMPERATURES.map(|temperature| measure(&logits, &targets, temperature));
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let best = (0..fits.len())
        .min_by(|&a, &b| fits[a].0.total_cmp(&fits[b].0))
        .unwrap();
    println!(
        "softmax_rows rows={rows} columns={columns} best={:.1} loss={:.4} losses={:.3} entropy={:.3} sure={}",
        TEMPERATURES[best],
        fits[best].0,
        fits.iter().map(|fit| fit.0).sum::<f64>(),
        fits.iter().map(|fit| fit.1).sum::<f64>(),
        fits.iter().map(|fit| fit.2).sum::<usize>()
    );
}

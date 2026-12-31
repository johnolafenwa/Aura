//! Turns the float32 weights of a model into int8, with one scale for each row, and
//! measures how much is lost.
//!
//! The scale of a row covers its largest weight, or a little less when cutting off the
//! largest weights gives a smaller error. One scale for the whole matrix is tried as well.
use std::time::Instant;

/// Parts of the largest weight that a scale may cover.
const COVERS: [f32; 8] = [1.0, 0.998, 0.996, 0.994, 0.99, 0.985, 0.98, 0.97];

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Matrix {
    rows: usize,
    columns: usize,
    values: Vec<f32>,
}

struct Quantized {
    columns: usize,
    codes: Vec<i8>,
    /// One for each row.
    scales: Vec<f32>,
    cut_rows: usize,
}

#[derive(Default)]
struct Loss {
    signal: f64,
    error: f64,
    largest: f32,
}

impl Loss {
    /// The size of the weights against the size of the error, in decibels.
    fn ratio(&self) -> f64 {
        10.0 * (self.signal / self.error).log10()
    }
}

/// Weights close to a bell curve, where rows differ in size and a few weights stand out.
fn random_matrix(rows: usize, columns: usize, rng: &mut Rng) -> Matrix {
    let mut values = Vec::with_capacity(rows * columns);
    for _ in 0..rows {
        let spread = (1 + rng.next() % 15) as f32 / 262144.0;
        for _ in 0..columns {
            let draw = rng.next();
            let mut noise = draw % 1024 + draw / 1024 % 1024 + draw / 1048576 % 1024 - 1534;
            if draw % 499 == 0 {
                noise *= 3;
            }
            values.push(noise as f32 * spread);
        }
    }
    Matrix {
        rows,
        columns,
        values,
    }
}

fn largest_size(values: &[f32]) -> f32 {
    values.iter().fold(0.0, |largest, v| largest.max(v.abs()))
}

fn quantize(value: f32, scale: f32) -> f32 {
    (value / scale).round_ties_even().clamp(-127.0, 127.0)
}

fn squared_error(values: &[f32], scale: f32) -> f64 {
    values
        .iter()
        .map(|&value| {
            let error = (value - quantize(value, scale) * scale) as f64;
            error * error
        })
        .sum()
}

/// Returns the best scale and whether it cuts off the largest weights.
fn choose_scale(values: &[f32]) -> (f32, bool) {
    let largest = largest_size(values);
    let mut best = largest / 127.0;
    let mut cut = false;
    let mut least = squared_error(values, best);
    for cover in &COVERS[1..] {
        let scale = largest * cover / 127.0;
        let error = squared_error(values, scale);
        if error < least {
            least = error;
            best = scale;
            cut = true;
        }
    }
    (best, cut)
}

fn quantize_rows(matrix: &Matrix) -> Quantized {
    let mut codes = Vec::with_capacity(matrix.values.len());
    let mut scales = Vec::with_capacity(matrix.rows);
    let mut cut_rows = 0;
    for values in matrix.values.chunks_exact(matrix.columns) {
        let (scale, cut) = choose_scale(values);
        codes.extend(values.iter().map(|&value| quantize(value, scale) as i8));
        scales.push(scale);
        cut_rows += cut as usize;
    }
    Quantized {
        columns: matrix.columns,
        codes,
        scales,
        cut_rows,
    }
}

fn restore(quantized: &Quantized) -> Vec<f32> {
    let mut values = Vec::with_capacity(quantized.codes.len());
    let rows = quantized.codes.chunks_exact(quantized.columns);
    for (codes, scale) in rows.zip(&quantized.scales) {
        values.extend(codes.iter().map(|&code| code as f32 * scale));
    }
    values
}

fn compare(loss: &mut Loss, before: &[f32], after: &[f32]) {
    for (old, new) in before.iter().zip(after) {
        let error = (old - new).abs();
        loss.largest = loss.largest.max(error);
        loss.signal += *old as f64 * *old as f64;
        loss.error += error as f64 * error as f64;
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let layers: usize = args[1].parse().unwrap();
    let width: usize = args[2].parse().unwrap();
    let mut rng = Rng { state: 316 };
    let mut model = Vec::new();
    for _ in 0..layers {
        model.push(random_matrix(width, width, &mut rng));
        model.push(random_matrix(width * 2, width, &mut rng));
        model.push(random_matrix(width, width * 2, &mut rng));
    }

    let started = Instant::now();
    let mut by_row = Loss::default();
    let mut whole = Loss::default();
    let mut cut_rows = 0;
    let mut checksum = 0;
    for matrix in &model {
        let quantized = quantize_rows(matrix);
        compare(&mut by_row, &matrix.values, &restore(&quantized));
        let scale = largest_size(&matrix.values) / 127.0;
        whole.error += squared_error(&matrix.values, scale);
        cut_rows += quantized.cut_rows;
        for &code in &quantized.codes {
            checksum = (checksum * 31 + code as i64 + 128) % 1000000007;
        }
    }
    whole.signal = by_row.signal;
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    println!(
        "quantize_int8 matrices={} cut_rows={cut_rows} row_db={:.3} whole_db={:.3} largest={:.6} checksum={checksum}",
        model.len(),
        by_row.ratio(),
        whole.ratio(),
        by_row.largest
    );
}

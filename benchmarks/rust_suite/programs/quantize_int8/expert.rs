//! Turns the float32 weights of a model into int8, with one scale for each row, and
//! measures how much is lost.
//!
//! Works on blocks of 16 weights in loops that the compiler turns into AVX2 where the CPU
//! has it. Error and signal are summed in 16 parts while the codes are made, so the weights
//! are never restored to memory.
use std::time::Instant;

const LANES: usize = 16;
/// Parts of the largest weight that a scale may cover.
const COVERS: [f32; 8] = [1.0, 0.998, 0.996, 0.994, 0.99, 0.985, 0.98, 0.97];
/// Adding this to a small number leaves no bits for a fraction, which rounds to even.
const ROUND: f32 = 12582912.0;
const MODULUS: u64 = 1000000007;

struct Rng {
    state: u64,
}

impl Rng {
    fn next(&mut self) -> u64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Matrix {
    columns: usize,
    values: Vec<f32>,
}

#[derive(Default)]
struct Totals {
    signal: f64,
    row_error: f64,
    whole_error: f64,
    largest: f32,
    cut_rows: usize,
    checksum: u64,
}

/// Weights close to a bell curve, where rows differ in size and a few weights stand out.
fn random_matrix(rows: usize, columns: usize, rng: &mut Rng) -> Matrix {
    let mut values = Vec::with_capacity(rows * columns);
    for _ in 0..rows {
        let spread = (1 + rng.next() % 15) as f32 / 262144.0;
        values.extend((0..columns).map(|_| {
            let draw = rng.next();
            let sum = draw % 1024 + draw / 1024 % 1024 + draw / 1048576 % 1024;
            let noise = sum as i32 - 1534;
            let times = if draw.is_multiple_of(499) { 3 } else { 1 };
            (noise * times) as f32 * spread
        }));
    }
    Matrix { columns, values }
}

#[inline(always)]
fn largest_size(values: &[f32]) -> f32 {
    let mut largest = [0f32; LANES];
    let (blocks, rest) = values.as_chunks::<LANES>();
    for block in blocks {
        for i in 0..LANES {
            let size = block[i].abs();
            largest[i] = if size > largest[i] { size } else { largest[i] };
        }
    }
    let sizes = rest.iter().map(|value| value.abs());
    largest.into_iter().chain(sizes).fold(0.0, f32::max)
}

#[inline(always)]
fn quantize(value: f32, scale: f32) -> f32 {
    let steps = value / scale;
    let low = if steps > -127.0 { steps } else { -127.0 };
    let both = if low < 127.0 { low } else { 127.0 };
    (both + ROUND) - ROUND
}

#[inline(always)]
fn squared_error(values: &[f32], scale: f32) -> f64 {
    let mut total = [0f64; LANES];
    let (blocks, rest) = values.as_chunks::<LANES>();
    for block in blocks {
        let error: [f32; LANES] =
            std::array::from_fn(|i| block[i] - quantize(block[i], scale) * scale);
        for i in 0..LANES {
            total[i] += error[i] as f64 * error[i] as f64;
        }
    }
    let rest = rest.iter().map(|&value| {
        let error = (value - quantize(value, scale) * scale) as f64;
        error * error
    });
    total.iter().sum::<f64>() + rest.sum::<f64>()
}

/// Writes the codes of one row and returns the sum of its squares and its largest error.
#[inline(always)]
fn write_codes(values: &[f32], scale: f32, codes: &mut [i8]) -> (f64, f32) {
    let mut signal = [0f64; LANES];
    let mut largest = [0f32; LANES];
    for (values, codes) in values.chunks(LANES).zip(codes.chunks_mut(LANES)) {
        for i in 0..values.len().min(codes.len()).min(LANES) {
            let code = quantize(values[i], scale);
            // SAFETY: `quantize` returns whole numbers from -127 to 127.
            codes[i] = unsafe { code.to_int_unchecked::<i32>() } as i8;
            let error = (values[i] - code * scale).abs();
            largest[i] = if error > largest[i] {
                error
            } else {
                largest[i]
            };
            signal[i] += values[i] as f64 * values[i] as f64;
        }
    }
    (signal.iter().sum(), largest.into_iter().fold(0.0, f32::max))
}

#[inline(always)]
fn quantize_matrix(matrix: &Matrix, codes: &mut [i8], totals: &mut Totals) {
    let mut matrix_largest = 0f32;
    let rows = matrix.values.chunks_exact(matrix.columns);
    for (values, codes) in rows.zip(codes.chunks_exact_mut(matrix.columns)) {
        let largest = largest_size(values);
        matrix_largest = matrix_largest.max(largest);
        let (mut best, mut least, mut choice) = (0.0, f64::INFINITY, 0);
        for (i, cover) in COVERS.iter().enumerate() {
            let scale = largest * cover / 127.0;
            let error = squared_error(values, scale);
            if error < least {
                (best, least, choice) = (scale, error, i);
            }
        }
        let (signal, largest_error) = write_codes(values, best, codes);
        totals.signal += signal;
        totals.row_error += least;
        totals.largest = totals.largest.max(largest_error);
        totals.cut_rows += (choice > 0) as usize;
    }
    totals.whole_error += squared_error(&matrix.values, matrix_largest / 127.0);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn quantize_matrix_avx2(matrix: &Matrix, codes: &mut [i8], totals: &mut Totals) {
    quantize_matrix(matrix, codes, totals);
}

fn quantize_model(model: &[Matrix]) -> Totals {
    let mut totals = Totals::default();
    let mut codes = Vec::new();
    // Eight codes go into the checksum at a time.
    let powers: [u64; 9] = std::array::from_fn(|i| 31u64.pow(i as u32) % MODULUS);
    for matrix in model {
        codes.resize(matrix.values.len(), 0);
        #[cfg(target_arch = "x86_64")]
        if is_x86_feature_detected!("avx2") {
            // SAFETY: the CPU has AVX2.
            unsafe { quantize_matrix_avx2(matrix, &mut codes, &mut totals) };
        } else {
            quantize_matrix(matrix, &mut codes, &mut totals);
        }
        #[cfg(not(target_arch = "x86_64"))]
        quantize_matrix(matrix, &mut codes, &mut totals);
        for block in codes.chunks(8) {
            let mut sum = totals.checksum * powers[block.len()];
            for (&code, power) in block.iter().rev().zip(powers) {
                sum += (code as i64 + 128) as u64 * power;
            }
            totals.checksum = sum % MODULUS;
        }
    }
    totals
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
    let totals = quantize_model(&model);
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let decibels = |error: f64| 10.0 * (totals.signal / error).log10();
    println!(
        "quantize_int8 matrices={} cut_rows={} row_db={:.3} whole_db={:.3} largest={:.6} checksum={}",
        model.len(),
        totals.cut_rows,
        decibels(totals.row_error),
        decibels(totals.whole_error),
        totals.largest,
        totals.checksum
    );
}

//! Runs layers of multi-head attention over a batch of token vectors. Each token looks
//! only at itself and the tokens before it.
//!
//! The gemm crate multiplies into buffers that are used again. Scores are made for a
//! block of tokens at a time, and only up to the last token of the block.
use gemm::{gemm, Parallelism};
use multiversion::multiversion;
use std::time::Instant;

const HEADS: usize = 8;
const LANES: usize = 16;
const TOKENS: usize = 32;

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

/// `count` numbers between -scale / 2 and scale / 2.
fn numbers(count: usize, scale: f64, rng: &mut Rng) -> Vec<f32> {
    (0..count)
        .map(|_| ((rng.unit() - 0.5) * scale) as f32)
        .collect()
}

struct Attention {
    /// Query, key, value and output.
    weights: [Vec<f32>; 4],
}

/// A block of numbers, and the steps to the next column and the next row.
type Block<'a> = (&'a [f32], usize, usize);

/// out = keep * out + factor * left * right, with rows of `out` next to each other.
fn multiply(
    out: &mut [f32],
    keep: bool,
    factor: f32,
    (left, left_column, left_row): Block,
    (right, right_column, right_row): Block,
    [rows, inner, columns]: [usize; 3],
) {
    let last = |column, row, rows, columns| column * (columns - 1) + row * (rows - 1);
    assert!(out.len() == rows * columns);
    assert!(last(left_column, left_row, rows, inner) < left.len());
    assert!(last(right_column, right_row, inner, columns) < right.len());
    // SAFETY: the asserts keep every step inside its block.
    unsafe {
        gemm(
            rows,
            columns,
            inner,
            out.as_mut_ptr(),
            1,
            columns as isize,
            keep,
            left.as_ptr(),
            left_column as isize,
            left_row as isize,
            right.as_ptr(),
            right_column as isize,
            right_row as isize,
            1.0,
            factor,
            false,
            false,
            false,
            Parallelism::None,
        );
    }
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

/// The sum of f of each number, in lanes.
#[inline(always)]
fn sum(values: &[f32], f: impl Fn(f32) -> f32) -> f32 {
    let mut lanes = [0.0f32; LANES];
    let (chunks, rest) = values.as_chunks::<LANES>();
    for chunk in chunks {
        for lane in 0..LANES {
            lanes[lane] += f(chunk[lane]);
        }
    }
    lanes.iter().sum::<f32>() + rest.iter().map(|&value| f(value)).sum::<f32>()
}

/// Softmax over the scores each token may see. The others become zero.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn softmax(scores: &mut [f32], first: usize, seen: usize) {
    for (row, scores) in scores.chunks_exact_mut(seen).enumerate() {
        let (scores, hidden) = scores.split_at_mut(first + row + 1);
        hidden.fill(0.0);
        let mut largest = f32::NEG_INFINITY;
        for &score in scores.iter() {
            largest = if score > largest { score } else { largest };
        }
        for score in scores.iter_mut() {
            *score = exp(*score - largest);
        }
        let factor = 1.0 / sum(scores, |weight| weight);
        for weight in scores {
            *weight *= factor;
        }
    }
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (batch, length, width, layers) = (args[0], args[1], args[2], args[3]);
    let size = width / HEADS;
    let mut rng = Rng { state: 5519 };
    let scale = 3.0 / (width as f64).sqrt();
    let blocks: Vec<Attention> = (0..layers)
        .map(|_| Attention {
            weights: std::array::from_fn(|_| numbers(width * width, scale, &mut rng)),
        })
        .collect();
    let mut x = numbers(batch * length * width, 4.0, &mut rng);
    let started = Instant::now();
    let mut parts = [0; 3].map(|_| vec![0.0; length * width]);
    let mut joined = vec![0.0; length * width];
    let mut scores = vec![0.0; TOKENS * length];
    let mut mixed = vec![0.0; TOKENS * size];
    for block in &blocks {
        for text in x.chunks_exact_mut(length * width) {
            for (part, weight) in parts.iter_mut().zip(&block.weights) {
                let shape = [length, width, width];
                multiply(
                    part,
                    false,
                    1.0,
                    (text, 1, width),
                    (weight, 1, width),
                    shape,
                );
            }
            let [q, k, v] = &parts;
            for head in 0..HEADS {
                let from = head * size;
                for first in (0..length).step_by(TOKENS) {
                    let rows = TOKENS.min(length - first);
                    let seen = first + rows;
                    let scores = &mut scores[..rows * seen];
                    multiply(
                        scores,
                        false,
                        1.0 / (size as f32).sqrt(),
                        (&q[first * width + from..], 1, width),
                        (&k[from..], width, 1),
                        [rows, size, seen],
                    );
                    softmax(scores, first, seen);
                    let mixed = &mut mixed[..rows * size];
                    let shape = [rows, seen, size];
                    multiply(
                        mixed,
                        false,
                        1.0,
                        (scores, 1, seen),
                        (&v[from..], 1, width),
                        shape,
                    );
                    for (row, mixed) in mixed.chunks_exact(size).enumerate() {
                        let to = (first + row) * width + from;
                        joined[to..to + size].copy_from_slice(mixed);
                    }
                }
            }
            let output = (&block.weights[3][..], 1, width);
            multiply(
                text,
                true,
                1.0,
                (&joined, 1, width),
                output,
                [length, width, width],
            );
        }
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let (mut total, mut last, mut peak) = (0.0, 0.0, 0.0f32);
    for (row, token) in x.chunks_exact(width).enumerate() {
        let square: f64 = token.iter().map(|value| (value * value) as f64).sum();
        total += square;
        if row % length == length - 1 {
            last += square;
        }
        peak = token.iter().fold(peak, |peak, value| peak.max(value.abs()));
    }
    println!(
        "attention_cpu tokens={} width={width} layers={layers} size={:.4} last={:.4} peak={peak:.3}",
        batch * length,
        total / x.len() as f64,
        last / (batch * width) as f64
    );
}

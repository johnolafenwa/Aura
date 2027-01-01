//! Normalises a batch of token vectors the two ways transformers do, with layer norm
//! (mean and spread) and RMS norm (size only), each with learned scales.
//!
//! One token goes through every block, in place and in lanes, before the next one.
use multiversion::multiversion;
use std::time::Instant;

const EPSILON: f32 = 0.00001;
const LANES: usize = 32;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }

    fn numbers(&mut self, count: usize, low: f64, spread: f64) -> Vec<f32> {
        (0..count)
            .map(|_| (low + self.next() as f64 / 2147483647.0 * spread) as f32)
            .collect()
    }
}

struct Block {
    scale: Vec<f32>,
    bias: Vec<f32>,
    rms_scale: Vec<f32>,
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

#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn normalise(x: &mut [f32], blocks: &[Block], width: usize) {
    for token in x.chunks_exact_mut(width) {
        for block in blocks {
            let mean = sum(token, |value| value) / width as f32;
            let variance = sum(token, |value| (value - mean) * (value - mean)) / width as f32;
            let factor = 1.0 / (variance + EPSILON).sqrt();
            let mut squares = [0.0f32; LANES];
            let (chunks, rest) = token.as_chunks_mut::<LANES>();
            let (scales, last_scales) = block.scale.as_chunks::<LANES>();
            let (biases, last_biases) = block.bias.as_chunks::<LANES>();
            for ((chunk, scale), bias) in chunks.iter_mut().zip(scales).zip(biases) {
                for lane in 0..LANES {
                    chunk[lane] += (chunk[lane] - mean) * factor * scale[lane] + bias[lane];
                    squares[lane] += chunk[lane] * chunk[lane];
                }
            }
            let mut total: f32 = squares.iter().sum();
            for ((value, scale), bias) in rest.iter_mut().zip(last_scales).zip(last_biases) {
                *value += (*value - mean) * factor * scale + bias;
                total += *value * *value;
            }
            let factor = 1.0 / (total / width as f32 + EPSILON).sqrt();
            for (value, scale) in token.iter_mut().zip(&block.rms_scale) {
                *value *= factor * scale;
            }
        }
    }
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (tokens, width) = (args[0] * args[1], args[2]);
    let mut rng = Rng { state: 4021 };
    let blocks: Vec<Block> = (0..4)
        .map(|_| Block {
            scale: rng.numbers(width, 0.5, 1.0),
            bias: rng.numbers(width, -0.5, 1.0),
            rms_scale: rng.numbers(width, 0.5, 1.0),
        })
        .collect();
    let mut x = Vec::with_capacity(tokens * width);
    for _ in 0..tokens {
        let level = rng.next() as f64 / 2147483647.0 * 4.0 - 2.0;
        let size = rng.next() as f64 / 2147483647.0 * 8.0 + 0.5;
        x.extend(rng.numbers(width, level - size / 2.0, size));
    }
    let started = Instant::now();
    normalise(&mut x, &blocks, width);
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let (mut mean, mut size, mut peak) = (0.0, 0.0, 0.0f32);
    for &value in &x {
        mean += value as f64;
        size += (value * value) as f64;
        peak = peak.max(value.abs());
    }
    println!(
        "layer_norm tokens={tokens} width={width} mean={:.5} size={:.4} peak={peak:.3}",
        mean / x.len() as f64,
        size / x.len() as f64
    );
}

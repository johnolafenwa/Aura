//! Runs a mixture-of-experts layer: a gate picks two experts for each token, tokens are
//! grouped by expert, and the weighted answers go back to their tokens.
//!
//! The gemm crate multiplies into buffers that are used again. An expert takes its tokens
//! in groups that fit the cache.
use gemm::{gemm, Parallelism};
use multiversion::multiversion;
use std::time::Instant;

/// The most tokens an expert takes at once.
const GROUP: usize = 128;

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

struct Layer {
    /// The widening and the narrowing weights of each expert.
    experts: Vec<[Vec<f32>; 2]>,
    gate: Vec<f32>,
    loads: Vec<usize>,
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

/// Adds each token to the lists of its two best experts.
fn route(scores: &[f32], experts: usize, visits: &mut [Vec<(u32, f32)>]) {
    for (token, scores) in scores.chunks_exact(experts).enumerate() {
        let (mut first, mut second) = (0, 1);
        if scores[1] > scores[0] {
            (first, second) = (1, 0);
        }
        let (mut best, mut next) = (scores[first], scores[second]);
        for (expert, &score) in scores.iter().enumerate().skip(2) {
            if score > next {
                if score > best {
                    (second, next) = (first, best);
                    (first, best) = (expert, score);
                } else {
                    (second, next) = (expert, score);
                }
            }
        }
        let share = 1.0 / (1.0 + (next - best).exp());
        visits[first].push((token as u32, share));
        visits[second].push((token as u32, 1.0 - share));
    }
}

#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn drop_negative(values: &mut [f32]) {
    for value in values {
        *value = value.max(0.0);
    }
}

#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn give_back(group: &[(u32, f32)], outputs: &[f32], width: usize, result: &mut [f32]) {
    for ((token, weight), output) in group.iter().zip(outputs.chunks_exact(width)) {
        let to = &mut result[*token as usize * width..][..width];
        for (to, value) in to.iter_mut().zip(output) {
            *to += 0.5 * weight * value;
        }
    }
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (tokens, width, experts) = (args[0], args[1], args[2]);
    let wide = 2 * width;
    let scale = 3.0 / (width as f64).sqrt();
    let mut rng = Rng { state: 16087 };
    let mut layers: Vec<Layer> = (0..3)
        .map(|_| Layer {
            experts: (0..experts)
                .map(|_| std::array::from_fn(|_| numbers(width * wide, scale, &mut rng)))
                .collect(),
            gate: numbers(width * experts, scale, &mut rng),
            loads: vec![0; experts],
        })
        .collect();
    let mut x = numbers(tokens * width, 2.0, &mut rng);
    let started = Instant::now();
    let mut next = x.clone();
    let mut scores = vec![0.0; tokens * experts];
    let mut visits = vec![Vec::new(); experts];
    let mut inputs = Vec::with_capacity(GROUP * width);
    let mut hidden = vec![0.0; GROUP * wide];
    let mut outputs = vec![0.0; GROUP * width];
    for layer in &mut layers {
        let gate = (&layer.gate[..], 1, experts);
        multiply(
            &mut scores,
            false,
            1.0,
            (&x, 1, width),
            gate,
            [tokens, width, experts],
        );
        visits.iter_mut().for_each(Vec::clear);
        route(&scores, experts, &mut visits);
        for ((visits, [widen, narrow]), load) in
            visits.iter().zip(&layer.experts).zip(&mut layer.loads)
        {
            *load = visits.len();
            for group in visits.chunks(GROUP) {
                inputs.clear();
                for (token, _) in group {
                    inputs.extend_from_slice(&x[*token as usize * width..][..width]);
                }
                let rows = group.len();
                let hidden = &mut hidden[..rows * wide];
                let widen = (&widen[..], 1, wide);
                multiply(
                    hidden,
                    false,
                    1.0,
                    (&inputs, 1, width),
                    widen,
                    [rows, width, wide],
                );
                drop_negative(hidden);
                let outputs = &mut outputs[..rows * width];
                let narrow = (&narrow[..], 1, width);
                multiply(
                    outputs,
                    false,
                    1.0,
                    (hidden, 1, wide),
                    narrow,
                    [rows, wide, width],
                );
                give_back(group, outputs, width, &mut next);
            }
        }
        x.copy_from_slice(&next);
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let loads = layers.iter().flat_map(|layer| &layer.loads);
    let (mut square, mut sum, mut peak) = (0.0, 0.0, 0.0f32);
    for &value in &x {
        square += (value * value) as f64;
        sum += value as f64;
        peak = peak.max(value.abs());
    }
    println!(
        "moe_routing tokens={tokens} width={width} experts={experts} least={} most={} square={:.4} mean={:.5} peak={peak:.3}",
        loads.clone().min().unwrap(),
        loads.max().unwrap(),
        square / x.len() as f64,
        sum / x.len() as f64
    );
}

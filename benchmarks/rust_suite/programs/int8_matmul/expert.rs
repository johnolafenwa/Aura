//! Runs quantized layers, as small devices do: int8 numbers times int8 weights, summed in
//! int32, then scaled back to int8 with whole-number arithmetic.
//!
//! The inputs are never below zero, so the VNNI instruction for uint8 times int8 fits. It
//! takes 64 products at once, for four outputs side by side. Other CPUs run a plain loop
//! that the compiler turns into vector code.
use multiversion::multiversion;
use std::time::Instant;

const SHIFT: i64 = 24;
const SIDE: usize = 4;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Layer {
    inputs: usize,
    outputs: usize,
    weights: Vec<i8>,
    bias: Vec<i32>,
    multipliers: Vec<i64>,
}

impl Layer {
    fn new(inputs: usize, outputs: usize, rng: &mut Rng) -> Layer {
        let weights = (0..inputs * outputs)
            .map(|_| (rng.next() % 255 - 127) as i8)
            .collect();
        let usual = (1 << SHIFT) / (50 * (inputs.isqrt() as i64 + 1));
        let (mut bias, mut multipliers) = (Vec::new(), Vec::new());
        for _ in 0..outputs {
            bias.push((rng.next() % 20001 - 10000) as i32);
            multipliers.push(usual / 2 + rng.next() % usual);
        }
        Layer {
            inputs,
            outputs,
            weights,
            bias,
            multipliers,
        }
    }

    fn forward(&self, x: &[u8], out: &mut Vec<u8>, totals: &mut Vec<i32>) {
        totals.resize(self.outputs, 0);
        out.clear();
        for row in x.chunks_exact(self.inputs) {
            products(row, &self.weights, totals);
            let scales = self.bias.iter().zip(&self.multipliers);
            out.extend(
                totals
                    .iter()
                    .zip(scales)
                    .map(|(total, (bias, multiplier))| {
                        let total = (total + bias) as i64;
                        ((total * multiplier + (1 << (SHIFT - 1))) >> SHIFT).clamp(0, 127) as u8
                    }),
            );
        }
    }
}

/// The product of the row with every row of weights.
fn products(row: &[u8], weights: &[i8], totals: &mut [i32]) {
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx512vnni") && is_x86_feature_detected!("avx512bw") {
        // SAFETY: the CPU has both features.
        return unsafe { products_vnni(row, weights, totals) };
    }
    products_plain(row, weights, totals);
}

#[multiversion(targets("x86_64+avx2"))]
fn products_plain(row: &[u8], weights: &[i8], totals: &mut [i32]) {
    for (total, weights) in totals.iter_mut().zip(weights.chunks_exact(row.len())) {
        *total = row
            .iter()
            .zip(weights)
            .map(|(value, weight)| *value as i32 * *weight as i32)
            .sum();
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vnni")]
fn products_vnni(row: &[u8], weights: &[i8], totals: &mut [i32]) {
    use std::arch::x86_64::*;
    let width = row.len();
    assert!(weights.len() == totals.len() * width);
    // SAFETY: a load reads only the bytes that its mask names, and those are inside.
    let load = |values: &[u8], at: usize| unsafe {
        let mask = u64::MAX >> (64 - (values.len() - at).min(64));
        _mm512_maskz_loadu_epi8(mask, values.as_ptr().add(at).cast())
    };
    // SAFETY: i8 and u8 have the same layout.
    let weights =
        unsafe { std::slice::from_raw_parts(weights.as_ptr().cast::<u8>(), weights.len()) };
    for (totals, weights) in totals.chunks_mut(SIDE).zip(weights.chunks(SIDE * width)) {
        let mut sums = [_mm512_setzero_si512(); SIDE];
        for at in (0..width).step_by(64) {
            let values = load(row, at);
            for (sum, weights) in sums.iter_mut().zip(weights.chunks_exact(width)) {
                *sum = _mm512_dpbusd_epi32(*sum, values, load(weights, at));
            }
        }
        for (total, sum) in totals.iter_mut().zip(sums) {
            *total = _mm512_reduce_add_epi32(sum);
        }
    }
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (rows, width, depth) = (args[0], args[1], args[2]);
    let mut rng = Rng { state: 11117 };
    let layers: Vec<Layer> = (0..depth)
        .map(|i| match i % 2 {
            0 => Layer::new(width, width / 2, &mut rng),
            _ => Layer::new(width / 2, width, &mut rng),
        })
        .collect();
    let mut x: Vec<u8> = (0..rows * width)
        .map(|_| (rng.next() % 128) as u8)
        .collect();
    let started = Instant::now();
    let (mut next, mut totals) = (Vec::new(), Vec::new());
    for layer in &layers {
        layer.forward(&x, &mut next, &mut totals);
        std::mem::swap(&mut x, &mut next);
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let (mut sum, mut zeros, mut full, mut checksum) = (0, 0, 0, 0);
    for value in x {
        sum += value as u64;
        zeros += (value == 0) as u64;
        full += (value == 127) as u64;
        checksum = (checksum * 31 + value as u64) % 1000000007;
    }
    println!(
        "int8_matmul rows={rows} width={width} depth={depth} sum={sum} zeros={zeros} full={full} checksum={checksum}"
    );
}

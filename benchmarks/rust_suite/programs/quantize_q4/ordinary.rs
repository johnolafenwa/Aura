//! Packs float32 weights into 4-bit blocks in the Q4_0 layout of ggml, and unpacks them.
//!
//! A block holds 32 weights in 18 bytes: a float16 scale, then two codes in each byte. The
//! weights are unpacked again to measure the error of each tensor.
use half::f16;
use std::time::Instant;

const BLOCK: usize = 32;
const BLOCK_BYTES: usize = 18;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// Weights close to a bell curve, larger in some blocks.
fn random_weights(count: usize, rng: &mut Rng) -> Vec<f32> {
    let mut values = Vec::with_capacity(count);
    for _ in 0..count / BLOCK {
        let spread = (1 + rng.next() % 40) as f32 / 262144.0;
        for _ in 0..BLOCK {
            let draw = rng.next();
            let noise = draw % 1024 + draw / 1024 % 1024 + draw / 1048576 % 1024 - 1534;
            values.push(noise as f32 * spread);
        }
    }
    values
}

/// The weight furthest from zero gets code 0, and code 8 stands for zero.
fn pack_block(values: &[f32], packed: &mut Vec<u8>) {
    let mut furthest = 0f32;
    for &value in values {
        if value.abs() > furthest.abs() {
            furthest = value;
        }
    }
    let scale = furthest / -8.0;
    let inverse = if scale != 0.0 { 1.0 / scale } else { 0.0 };
    packed.extend(f16::from_f32(scale).to_le_bytes());
    let (first, second) = values.split_at(BLOCK / 2);
    for (a, b) in first.iter().zip(second) {
        let low = ((a * inverse + 8.5) as u8).min(15);
        let high = ((b * inverse + 8.5) as u8).min(15);
        packed.push(low | high << 4);
    }
}

fn pack(values: &[f32]) -> Vec<u8> {
    let mut packed = Vec::with_capacity(values.len() / BLOCK * BLOCK_BYTES);
    for block in values.as_chunks::<BLOCK>().0.iter() {
        pack_block(block, &mut packed);
    }
    packed
}

fn unpack(packed: &[u8]) -> Vec<f32> {
    let mut values = Vec::with_capacity(packed.len() / BLOCK_BYTES * BLOCK);
    for block in packed.as_chunks::<BLOCK_BYTES>().0.iter() {
        let scale = f16::from_le_bytes([block[0], block[1]]).to_f32();
        let codes = &block[2..];
        values.extend(codes.iter().map(|b| ((b & 15) as i32 - 8) as f32 * scale));
        values.extend(codes.iter().map(|b| ((b >> 4) as i32 - 8) as f32 * scale));
    }
    values
}

#[derive(Default)]
struct Totals {
    signal: f64,
    error: f64,
    largest: f32,
    checksum: u64,
}

impl Totals {
    fn add(&mut self, values: &[f32], packed: &[u8], restored: &[f32]) {
        for (value, other) in values.iter().zip(restored) {
            let error = (value - other).abs();
            self.largest = self.largest.max(error);
            self.signal += *value as f64 * *value as f64;
            self.error += error as f64 * error as f64;
        }
        for &byte in packed {
            self.checksum = (self.checksum * 263 + byte as u64) % 1000000007;
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let tensors: usize = args[1].parse().unwrap();
    let blocks: usize = args[2].parse().unwrap();
    let mut rng = Rng { state: 317 };
    let model: Vec<Vec<f32>> = (0..tensors)
        .map(|_| random_weights(blocks * BLOCK, &mut rng))
        .collect();

    let started = Instant::now();
    let mut totals = Totals::default();
    let mut size = 0;
    for values in &model {
        let packed = pack(values);
        totals.add(values, &packed, &unpack(&packed));
        size += packed.len();
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let decibels = 10.0 * (totals.signal / totals.error).log10();
    println!(
        "quantize_q4 tensors={tensors} bytes={size} db={decibels:.3} largest={:.6} checksum={}",
        totals.largest, totals.checksum
    );
}

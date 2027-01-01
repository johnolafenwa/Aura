//! Stores float32 numbers as float16 and as bfloat16, reads them back, and measures the loss.
//!
//! Rounding is to the nearest number that the format has, and ties go to the even one. The
//! numbers include ties, some too large for float16, and some too small for its full precision.
use half::{bf16, f16};
use std::time::Instant;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// One number in four has few bits, so that it lies halfway between two results.
fn random_values(count: usize, rng: &mut Rng) -> Vec<f32> {
    let mut values = Vec::with_capacity(count);
    for _ in 0..count {
        let mut fraction = rng.next() % 8388608;
        let draw = rng.next();
        if draw % 8 == 0 {
            fraction = fraction / 4096 * 4096;
        } else if draw % 8 == 1 {
            fraction = fraction / 32768 * 32768;
        }
        let size = (8388608 + fraction) as f64 * 2f64.powi((draw / 16 % 44 - 50) as i32);
        values.push(if draw / 8 % 2 == 0 { size } else { -size } as f32);
    }
    values
}

#[derive(Default)]
struct Loss {
    infinite: usize,
    zeros: usize,
    exact: usize,
    error: f64,
    checksum: u64,
}

fn measure(values: &[f32], packed: &[u16], restored: &[f32]) -> Loss {
    let mut loss = Loss::default();
    for ((value, other), bits) in values.iter().zip(restored).zip(packed) {
        let (value, other) = (*value as f64, *other as f64);
        if other == value {
            loss.exact += 1;
        } else if other == 0.0 {
            loss.zeros += 1;
        } else if other.is_infinite() {
            loss.infinite += 1;
        } else {
            loss.error += ((other - value) / value).abs();
        }
        loss.checksum = (loss.checksum * 31 + *bits as u64) % 1000000007;
    }
    loss
}

fn report(name: &str, loss: &Loss, count: usize) -> String {
    format!(
        " {name}_exact={} {name}_infinite={} {name}_zeros={} {name}_error={:.4} {name}_checksum={}",
        loss.exact,
        loss.infinite,
        loss.zeros,
        loss.error / count as f64 * 1000.0,
        loss.checksum
    )
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let count: usize = args[1].parse().unwrap();
    let values = random_values(count, &mut Rng { state: 318 });

    let started = Instant::now();
    let packed: Vec<u16> = values.iter().map(|v| f16::from_f32(*v).to_bits()).collect();
    let restored: Vec<f32> = packed.iter().map(|b| f16::from_bits(*b).to_f32()).collect();
    let first = measure(&values, &packed, &restored);
    let packed: Vec<u16> = values
        .iter()
        .map(|v| bf16::from_f32(*v).to_bits())
        .collect();
    let restored: Vec<f32> = packed
        .iter()
        .map(|b| bf16::from_bits(*b).to_f32())
        .collect();
    let second = measure(&values, &packed, &restored);
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    println!(
        "half_floats values={count}{}{}",
        report("f16", &first, count),
        report("bf16", &second, count)
    );
}

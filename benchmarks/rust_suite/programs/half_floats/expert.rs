//! Stores float32 numbers as float16 and as bfloat16, reads them back, and measures the loss.
//!
//! Takes blocks that fit in the cache. The half crate converts whole blocks to float16 with
//! the CPU's own instructions, bfloat16 is rounded on the bits, and the loss is counted
//! without branches so that the compiler can use AVX2.
use half::f16;
use half::slice::HalfFloatSliceExt;
use std::array::from_fn;
use std::time::Instant;

const BLOCK: usize = 2048;
const LANES: usize = 8;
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

/// One number in four has few bits, so that it lies halfway between two results.
fn random_values(count: usize, rng: &mut Rng) -> Vec<f32> {
    let mut value = || {
        let fraction = rng.next() as u32 % 8388608;
        let draw = rng.next() as u32;
        let fraction = match draw % 8 {
            0 => fraction & !4095,
            1 => fraction & !32767,
            _ => fraction,
        };
        // The exponent runs from -27 to 16.
        f32::from_bits((draw / 8 % 2) << 31 | (100 + draw / 16 % 44) << 23 | fraction)
    };
    (0..count).map(|_| value()).collect()
}

#[derive(Default)]
struct Loss {
    infinite: u64,
    zeros: u64,
    exact: u64,
    error: [f64; LANES],
    checksum: u64,
}

/// The nearest bfloat16, as bits.
#[inline(always)]
fn round_to_bf16(value: f32) -> u16 {
    let bits = value.to_bits();
    // Adds just under a half, or a half where the last bit kept is odd.
    ((bits + 0x7fff + (bits >> 16 & 1)) >> 16) as u16
}

#[inline(always)]
fn add_block(loss: &mut Loss, values: &[f32], restored: &[f32], packed: &[u16]) {
    let (mut infinite, mut zeros, mut exact) = ([0u32; LANES], [0u32; LANES], [0u32; LANES]);
    let mut error = loss.error;
    for (values, restored) in values.chunks(LANES).zip(restored.chunks(LANES)) {
        for i in 0..values.len().min(restored.len()).min(LANES) {
            let (value, other) = (values[i], restored[i]);
            let same = value == other;
            let zero = other == 0.0;
            let large = other.abs() == f32::INFINITY;
            exact[i] += same as u32;
            zeros[i] += zero as u32;
            infinite[i] += large as u32;
            let part = ((other as f64 - value as f64) / value as f64).abs();
            error[i] += if zero | large { 0.0 } else { part };
        }
    }
    loss.error = error;
    loss.exact += exact.iter().sum::<u32>() as u64;
    loss.zeros += zeros.iter().sum::<u32>() as u64;
    loss.infinite += infinite.iter().sum::<u32>() as u64;
    // Eight numbers go into the checksum at a time.
    let powers: [u64; 9] = from_fn(|i| 31u64.pow(i as u32) % MODULUS);
    for bits in packed.chunks(8) {
        let mut sum = loss.checksum * powers[bits.len()];
        for (&bits, power) in bits.iter().rev().zip(powers) {
            sum += bits as u64 * power;
        }
        loss.checksum = sum % MODULUS;
    }
}

#[inline(always)]
fn convert(values: &[f32], losses: &mut [Loss; 2]) {
    let mut halves = [f16::ZERO; BLOCK];
    let mut packed = [0u16; BLOCK];
    let mut restored = [0f32; BLOCK];
    for values in values.chunks(BLOCK) {
        let count = values.len();
        halves[..count].convert_from_f32_slice(values);
        halves[..count].convert_to_f32_slice(&mut restored[..count]);
        let bits = halves[..count].reinterpret_cast();
        add_block(&mut losses[0], values, &restored[..count], bits);
        for ((value, packed), restored) in values.iter().zip(&mut packed).zip(&mut restored) {
            *packed = round_to_bf16(*value);
            *restored = f32::from_bits((*packed as u32) << 16);
        }
        add_block(&mut losses[1], values, &restored[..count], &packed[..count]);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn convert_avx2(values: &[f32], losses: &mut [Loss; 2]) {
    convert(values, losses);
}

fn report(name: &str, loss: &Loss, count: usize) -> String {
    format!(
        " {name}_exact={} {name}_infinite={} {name}_zeros={} {name}_error={:.4} {name}_checksum={}",
        loss.exact,
        loss.infinite,
        loss.zeros,
        loss.error.iter().sum::<f64>() / count as f64 * 1000.0,
        loss.checksum
    )
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let count: usize = args[1].parse().unwrap();
    let values = random_values(count, &mut Rng { state: 318 });

    let started = Instant::now();
    let mut losses = [Loss::default(), Loss::default()];
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") {
        // SAFETY: the CPU has AVX2.
        unsafe { convert_avx2(&values, &mut losses) };
    } else {
        convert(&values, &mut losses);
    }
    #[cfg(not(target_arch = "x86_64"))]
    convert(&values, &mut losses);
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    println!(
        "half_floats values={count}{}{}",
        report("f16", &losses[0], count),
        report("bf16", &losses[1], count)
    );
}

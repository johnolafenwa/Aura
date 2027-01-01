//! Packs float32 weights into 4-bit blocks in the Q4_0 layout of ggml, and unpacks them.
//!
//! Works on whole blocks of 32 weights in loops that the compiler turns into AVX2 where the
//! CPU has it. Each block is packed, unpacked and compared before the next one, so the
//! unpacked weights stay in registers and the cache.
use half::f16;
use std::array::from_fn;
use std::time::Instant;

const BLOCK: usize = 32;
const BLOCK_BYTES: usize = 18;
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

/// Weights close to a bell curve, larger in some blocks.
fn random_weights(blocks: usize, rng: &mut Rng) -> Vec<[f32; BLOCK]> {
    (0..blocks)
        .map(|_| {
            let spread = (1 + rng.next() % 40) as f32 / 262144.0;
            from_fn(|_| {
                let draw = rng.next();
                let sum = draw % 1024 + draw / 1024 % 1024 + draw / 1048576 % 1024;
                (sum as i32 - 1534) as f32 * spread
            })
        })
        .collect()
}

/// The first weight furthest from zero gets code 0, and code 8 stands for zero.
#[inline(always)]
fn pack_block(values: &[f32; BLOCK]) -> [u8; BLOCK_BYTES] {
    let mut sizes = [0f32; 8];
    for part in values.as_chunks::<8>().0 {
        sizes = from_fn(|i| {
            if part[i].abs() > sizes[i] {
                part[i].abs()
            } else {
                sizes[i]
            }
        });
    }
    let largest = sizes.into_iter().fold(0.0, f32::max);
    let found = values.iter().find(|value| value.abs() == largest);
    let scale = found.unwrap() / -8.0;
    let inverse = if scale != 0.0 { 1.0 / scale } else { 0.0 };
    let codes: [i32; BLOCK] = from_fn(|i| {
        // SAFETY: the furthest weight times `inverse` is about -8, so this is from 0 to 17.
        let code = unsafe { (values[i] * inverse + 8.5).to_int_unchecked::<i32>() };
        code.min(15)
    });
    let [a, b] = f16::from_f32(scale).to_le_bytes();
    let mut packed = [0; BLOCK_BYTES];
    packed[0] = a;
    packed[1] = b;
    for i in 0..BLOCK / 2 {
        packed[2 + i] = (codes[i] | codes[BLOCK / 2 + i] << 4) as u8;
    }
    packed
}

#[inline(always)]
fn unpack_block(packed: &[u8; BLOCK_BYTES]) -> [f32; BLOCK] {
    let scale = f16::from_le_bytes([packed[0], packed[1]]).to_f32();
    let mut codes = [0u8; BLOCK];
    for i in 0..BLOCK / 2 {
        codes[i] = packed[2 + i] & 15;
        codes[BLOCK / 2 + i] = packed[2 + i] >> 4;
    }
    from_fn(|i| (codes[i] as i32 - 8) as f32 * scale)
}

#[derive(Default)]
struct Totals {
    signal: [f64; 8],
    error: [f64; 8],
    largest: [f32; 8],
    checksum: u64,
}

#[inline(always)]
fn pack(blocks: &[[f32; BLOCK]], packed: &mut Vec<[u8; BLOCK_BYTES]>, totals: &mut Totals) {
    packed.clear();
    let (mut signal, mut total, mut largest) = (totals.signal, totals.error, totals.largest);
    for values in blocks {
        let block = pack_block(values);
        let restored = unpack_block(&block);
        for at in (0..BLOCK).step_by(8) {
            for i in 0..8 {
                let value = values[at + i];
                let error = (value - restored[at + i]).abs();
                largest[i] = if error > largest[i] {
                    error
                } else {
                    largest[i]
                };
                signal[i] += value as f64 * value as f64;
                total[i] += error as f64 * error as f64;
            }
        }
        packed.push(block);
    }
    (totals.signal, totals.error, totals.largest) = (signal, total, largest);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn pack_avx2(blocks: &[[f32; BLOCK]], packed: &mut Vec<[u8; BLOCK_BYTES]>, totals: &mut Totals) {
    pack(blocks, packed, totals);
}

fn pack_model(model: &[Vec<[f32; BLOCK]>]) -> Totals {
    let mut totals = Totals::default();
    let mut packed = Vec::new();
    // Six bytes go into the checksum at a time.
    let powers: [u64; 7] = from_fn(|i| (0..i).fold(1, |power, _| power * 263 % MODULUS));
    for blocks in model {
        #[cfg(target_arch = "x86_64")]
        if is_x86_feature_detected!("avx2") {
            // SAFETY: the CPU has AVX2.
            unsafe { pack_avx2(blocks, &mut packed, &mut totals) };
        } else {
            pack(blocks, &mut packed, &mut totals);
        }
        #[cfg(not(target_arch = "x86_64"))]
        pack(blocks, &mut packed, &mut totals);
        for part in packed.as_flattened().as_chunks::<6>().0 {
            let sum: u64 = (0..6).map(|i| part[i] as u64 * powers[5 - i]).sum();
            totals.checksum = (totals.checksum * powers[6] + sum) % MODULUS;
        }
    }
    totals
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let tensors: usize = args[1].parse().unwrap();
    let blocks: usize = args[2].parse().unwrap();
    let mut rng = Rng { state: 317 };
    let model: Vec<_> = (0..tensors)
        .map(|_| random_weights(blocks, &mut rng))
        .collect();

    let started = Instant::now();
    let totals = pack_model(&model);
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let signal: f64 = totals.signal.iter().sum();
    let error: f64 = totals.error.iter().sum();
    println!(
        "quantize_q4 tensors={tensors} bytes={} db={:.3} largest={:.6} checksum={}",
        tensors * blocks * BLOCK_BYTES,
        10.0 * (signal / error).log10(),
        totals.largest.into_iter().fold(0.0, f32::max),
        totals.checksum
    );
}

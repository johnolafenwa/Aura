//! Writes text with a small Llama-style model on the CPU, one token at a time,
//! with a key/value cache and the most likely token each time.
//!
//! Every buffer is made once, dot products add 32 lanes side by side, and the loops
//! use AVX2 when the processor has it. The cache keeps each head's rows together.
use std::time::Instant;

const VOCAB: usize = 1024;
const HEAD_SIZE: usize = 32;
const LANES: usize = 32;

struct Rng {
    state: u64,
}

impl Rng {
    fn next(&mut self) -> u64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }

    fn matrix(&mut self, rows: usize, columns: usize, scale: f64) -> Vec<f32> {
        (0..rows * columns)
            .map(|_| (((self.next() % 20001) as f64 - 10000.0) / 10000.0 * scale) as f32)
            .collect()
    }

    fn norm_weights(&mut self, dim: usize) -> Vec<f32> {
        let mut weights = self.matrix(1, dim, 0.1);
        weights.iter_mut().for_each(|weight| *weight += 1.0);
        weights
    }
}

/// The widths are all multiples of the lane count.
#[inline(always)]
fn dot<const FMA: bool>(a: &[f32], b: &[f32]) -> f32 {
    let mut sums = [0.0; LANES];
    let (a, _) = a.as_chunks::<LANES>();
    let (b, _) = b.as_chunks::<LANES>();
    for (a, b) in a.iter().zip(b) {
        for lane in 0..LANES {
            sums[lane] = if FMA {
                a[lane].mul_add(b[lane], sums[lane])
            } else {
                sums[lane] + a[lane] * b[lane]
            };
        }
    }
    let eight: [f32; 8] =
        std::array::from_fn(|i| sums[i] + sums[i + 8] + sums[i + 16] + sums[i + 24]);
    let four: [f32; 4] = std::array::from_fn(|i| eight[i] + eight[i + 4]);
    four[0] + four[1] + four[2] + four[3]
}

#[inline(always)]
fn times<const FMA: bool>(matrix: &[f32], x: &[f32], out: &mut [f32]) {
    for (row, out) in matrix.chunks_exact(x.len()).zip(out) {
        *out = dot::<FMA>(row, x);
    }
}

/// e to the power x, from a polynomial, so that loops over it use the lanes.
#[inline(always)]
fn exp(x: f32) -> f32 {
    let x = x.clamp(-87.0, 88.0);
    // Adding this number rounds to a whole number in the low bits.
    let magic = 12582912.0;
    let shifted = x * std::f32::consts::LOG2_E + magic;
    let whole = shifted - magic;
    let part = x - whole * 0.693_359_4 + whole * 2.121_944_4e-4;
    let power = f32::from_bits(shifted.to_bits().wrapping_add(127) << 23);
    let series = 1.0 / 720.0;
    let series = series * part + 1.0 / 120.0;
    let series = series * part + 1.0 / 24.0;
    let series = series * part + 1.0 / 6.0;
    let series = series * part + 0.5;
    let series = series * part + 1.0;
    (series * part + 1.0) * power
}

#[inline(always)]
fn rms_norm<const FMA: bool>(x: &[f32], weights: &[f32], out: &mut [f32]) {
    let mean = dot::<FMA>(x, x) / x.len() as f32;
    let scale = 1.0 / (mean + 0.00001).sqrt();
    for ((out, x), weight) in out.iter_mut().zip(x).zip(weights) {
        *out = x * scale * weight;
    }
}

struct Layer {
    query: Vec<f32>,
    key: Vec<f32>,
    value: Vec<f32>,
    output: Vec<f32>,
    gate: Vec<f32>,
    up: Vec<f32>,
    down: Vec<f32>,
    attention_norm: Vec<f32>,
    feed_norm: Vec<f32>,
    /// All positions of the first head, then all positions of the next.
    keys: Vec<f32>,
    values: Vec<f32>,
}

struct Model {
    dim: usize,
    length: usize,
    embedding: Vec<f32>,
    layers: Vec<Layer>,
    final_norm: Vec<f32>,
    head: Vec<f32>,
    turns: Vec<[(f32, f32); HEAD_SIZE / 2]>,
}

struct Buffers {
    x: Vec<f32>,
    normed: Vec<f32>,
    query: Vec<f32>,
    key: Vec<f32>,
    value: Vec<f32>,
    mixed: Vec<f32>,
    hidden: Vec<f32>,
    up: Vec<f32>,
    weights: Vec<f32>,
    scores: Vec<f32>,
}

fn rotate(x: &mut [f32], turns: &[(f32, f32); HEAD_SIZE / 2]) {
    for head in x.as_chunks_mut::<HEAD_SIZE>().0 {
        for (pair, (cosine, sine)) in head.as_chunks_mut::<2>().0.iter_mut().zip(turns) {
            let [left, right] = *pair;
            *pair = [left * cosine - right * sine, left * sine + right * cosine];
        }
    }
}

impl Model {
    fn new(dim: usize, layer_count: usize, length: usize) -> Model {
        let mut rng = Rng { state: 6101 };
        let hidden = dim * 8 / 3 / 32 * 32;
        let spread = 1.7 / (dim as f64).sqrt();
        let embedding = rng.matrix(VOCAB, dim, 1.0);
        let layers = (0..layer_count)
            .map(|_| Layer {
                query: rng.matrix(dim, dim, spread),
                key: rng.matrix(dim, dim, spread),
                value: rng.matrix(dim, dim, spread),
                output: rng.matrix(dim, dim, spread),
                gate: rng.matrix(hidden, dim, spread),
                up: rng.matrix(hidden, dim, spread),
                down: rng.matrix(dim, hidden, spread),
                attention_norm: rng.norm_weights(dim),
                feed_norm: rng.norm_weights(dim),
                keys: vec![0.0; length * dim],
                values: vec![0.0; length * dim],
            })
            .collect();
        let final_norm = rng.norm_weights(dim);
        let head = rng.matrix(VOCAB, dim, spread);
        let half = HEAD_SIZE / 2;
        let turns = (0..length)
            .map(|position| {
                std::array::from_fn(|i| {
                    let angle = position as f64 * 10000f64.powf(-(i as f64) / half as f64);
                    (angle.cos() as f32, angle.sin() as f32)
                })
            })
            .collect();
        Model {
            dim,
            length,
            embedding,
            layers,
            final_norm,
            head,
            turns,
        }
    }

    fn buffers(&self) -> Buffers {
        let hidden = self.dim * 8 / 3 / 32 * 32;
        Buffers {
            x: vec![0.0; self.dim],
            normed: vec![0.0; self.dim],
            query: vec![0.0; self.dim],
            key: vec![0.0; self.dim],
            value: vec![0.0; self.dim],
            mixed: vec![0.0; self.dim],
            hidden: vec![0.0; hidden],
            up: vec![0.0; hidden],
            weights: vec![0.0; self.length],
            scores: vec![0.0; VOCAB],
        }
    }

    #[inline(always)]
    fn forward<const FMA: bool>(&mut self, token: usize, position: usize, b: &mut Buffers) {
        let dim = self.dim;
        b.x.copy_from_slice(&self.embedding[token * dim..(token + 1) * dim]);
        for layer in &mut self.layers {
            rms_norm::<FMA>(&b.x, &layer.attention_norm, &mut b.normed);
            times::<FMA>(&layer.query, &b.normed, &mut b.query);
            times::<FMA>(&layer.key, &b.normed, &mut b.key);
            times::<FMA>(&layer.value, &b.normed, &mut b.value);
            rotate(&mut b.query, &self.turns[position]);
            rotate(&mut b.key, &self.turns[position]);
            let weights = &mut b.weights[..position + 1];
            let root = 1.0 / (HEAD_SIZE as f32).sqrt();
            for start in (0..dim).step_by(HEAD_SIZE) {
                let base = start * self.length;
                let own = base + position * HEAD_SIZE;
                let head = start..start + HEAD_SIZE;
                layer.keys[own..own + HEAD_SIZE].copy_from_slice(&b.key[head.clone()]);
                layer.values[own..own + HEAD_SIZE].copy_from_slice(&b.value[head.clone()]);
                let keys = layer.keys[base..].as_chunks::<HEAD_SIZE>().0;
                let query = &b.query[head.clone()];
                let mut top = f32::MIN;
                for (weight, key) in weights.iter_mut().zip(keys) {
                    *weight = dot::<FMA>(query, key) * root;
                    top = top.max(*weight);
                }
                for weight in weights.iter_mut() {
                    *weight = exp(*weight - top);
                }
                let scale = 1.0 / weights.iter().sum::<f32>();
                let mut mixed = [0.0; HEAD_SIZE];
                let values = layer.values[base..].as_chunks::<HEAD_SIZE>().0;
                for (weight, value) in weights.iter().zip(values) {
                    let weight = weight * scale;
                    for (mixed, value) in mixed.iter_mut().zip(value) {
                        *mixed += weight * value;
                    }
                }
                b.mixed[head].copy_from_slice(&mixed);
            }
            times::<FMA>(&layer.output, &b.mixed, &mut b.normed);
            for (x, more) in b.x.iter_mut().zip(&b.normed) {
                *x += more;
            }
            rms_norm::<FMA>(&b.x, &layer.feed_norm, &mut b.normed);
            times::<FMA>(&layer.gate, &b.normed, &mut b.hidden);
            times::<FMA>(&layer.up, &b.normed, &mut b.up);
            for (gate, up) in b.hidden.iter_mut().zip(&b.up) {
                *gate = *gate / (1.0 + exp(-*gate)) * up;
            }
            times::<FMA>(&layer.down, &b.hidden, &mut b.normed);
            for (x, more) in b.x.iter_mut().zip(&b.normed) {
                *x += more;
            }
        }
        rms_norm::<FMA>(&b.x, &self.final_norm, &mut b.normed);
        times::<FMA>(&self.head, &b.normed, &mut b.scores);
    }

    #[inline(always)]
    fn generate<const FMA: bool>(&mut self, prompt: &[usize], count: usize) -> (usize, f64) {
        let mut buffers = self.buffers();
        for (i, token) in prompt.iter().enumerate() {
            self.forward::<FMA>(*token, i, &mut buffers);
        }
        let mut checksum = 0;
        let mut total = 0.0;
        for i in 0..count {
            let scores = &buffers.scores;
            let top = scores.iter().copied().fold(f32::MIN, f32::max);
            let token = scores.iter().position(|score| *score == top).unwrap();
            checksum = (checksum * 31 + token) % 1000000007;
            total += top as f64;
            self.forward::<FMA>(token, prompt.len() + i, &mut buffers);
        }
        (checksum, total)
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma")]
    fn generate_avx2(&mut self, prompt: &[usize], count: usize) -> (usize, f64) {
        self.generate::<true>(prompt, count)
    }

    fn run(&mut self, prompt: &[usize], count: usize) -> (usize, f64) {
        #[cfg(target_arch = "x86_64")]
        if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") {
            // SAFETY: the processor has both features.
            return unsafe { self.generate_avx2(prompt, count) };
        }
        self.generate::<{ cfg!(target_arch = "aarch64") }>(prompt, count)
    }
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let [dim, layers, prompt, count] = args[..] else {
        panic!("give the width, the layers, the prompt length and the new tokens")
    };
    let mut model = Model::new(dim, layers, prompt + count);
    let mut rng = Rng { state: 6102 };
    let tokens: Vec<usize> = (0..prompt).map(|_| rng.next() as usize % VOCAB).collect();
    let started = Instant::now();
    let (checksum, total) = model.run(&tokens, count);
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    println!(
        "llama_generate dim={dim} layers={layers} prompt={prompt} new={count} checksum={checksum} scores={total:.1}"
    );
}

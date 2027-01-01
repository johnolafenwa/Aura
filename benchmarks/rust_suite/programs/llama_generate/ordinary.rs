//! Writes text with a small Llama-style model on the CPU, one token at a time,
//! with a key/value cache and the most likely token each time.
//!
//! The weights are random numbers from a seed. The model has RMS norms, rotary
//! positions, several attention heads and a gated feed-forward part.
use std::time::Instant;

const VOCAB: usize = 1024;
const HEAD_SIZE: usize = 32;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }

    /// Evenly spread numbers around zero.
    fn matrix(&mut self, rows: usize, columns: usize, scale: f64) -> Matrix {
        let values = (0..rows * columns)
            .map(|_| ((self.next() % 20001 - 10000) as f64 / 10000.0 * scale) as f32)
            .collect();
        Matrix { columns, values }
    }

    fn norm_weights(&mut self, dim: usize) -> Vec<f32> {
        let around_zero = self.matrix(1, dim, 0.1).values;
        around_zero.iter().map(|value| value + 1.0).collect()
    }
}

struct Matrix {
    columns: usize,
    values: Vec<f32>,
}

impl Matrix {
    fn zeros(rows: usize, columns: usize) -> Matrix {
        let values = vec![0.0; rows * columns];
        Matrix { columns, values }
    }

    fn row(&self, row: usize) -> &[f32] {
        &self.values[row * self.columns..(row + 1) * self.columns]
    }

    fn row_mut(&mut self, row: usize) -> &mut [f32] {
        &mut self.values[row * self.columns..(row + 1) * self.columns]
    }

    fn times(&self, x: &[f32]) -> Vec<f32> {
        self.values
            .chunks_exact(self.columns)
            .map(|row| dot(row, x))
            .collect()
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

struct Layer {
    query: Matrix,
    key: Matrix,
    value: Matrix,
    output: Matrix,
    gate: Matrix,
    up: Matrix,
    down: Matrix,
    attention_norm: Vec<f32>,
    feed_norm: Vec<f32>,
    /// One row for each position seen so far.
    keys: Matrix,
    values: Matrix,
}

/// The turn of each pair of numbers at each position.
struct Turns {
    cosines: Matrix,
    sines: Matrix,
}

struct Model {
    embedding: Matrix,
    layers: Vec<Layer>,
    final_norm: Vec<f32>,
    head: Matrix,
    turns: Turns,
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
                keys: Matrix::zeros(length, dim),
                values: Matrix::zeros(length, dim),
            })
            .collect();
        let final_norm = rng.norm_weights(dim);
        let head = rng.matrix(VOCAB, dim, spread);
        let half = HEAD_SIZE / 2;
        let mut turns = Turns {
            cosines: Matrix::zeros(length, half),
            sines: Matrix::zeros(length, half),
        };
        for position in 0..length {
            for i in 0..half {
                let rate = 10000f64.powf(-(i as f64) / half as f64);
                let angle = position as f64 * rate;
                turns.cosines.row_mut(position)[i] = angle.cos() as f32;
                turns.sines.row_mut(position)[i] = angle.sin() as f32;
            }
        }
        Model {
            embedding,
            layers,
            final_norm,
            head,
            turns,
        }
    }

    /// Runs one token at one position and returns a score for each next token.
    fn forward(&mut self, token: usize, position: usize) -> Vec<f32> {
        let mut x = self.embedding.row(token).to_vec();
        for layer in &mut self.layers {
            let normed = rms_norm(&x, &layer.attention_norm);
            add(&mut x, &layer.attend(&normed, position, &self.turns));
            let normed = rms_norm(&x, &layer.feed_norm);
            add(&mut x, &layer.feed_forward(&normed));
        }
        self.head.times(&rms_norm(&x, &self.final_norm))
    }
}

fn add(x: &mut [f32], other: &[f32]) {
    for (x, other) in x.iter_mut().zip(other) {
        *x += other;
    }
}

fn rms_norm(x: &[f32], weights: &[f32]) -> Vec<f32> {
    let mean = dot(x, x) / x.len() as f32;
    let scale = 1.0 / (mean + 0.00001).sqrt();
    x.iter()
        .zip(weights)
        .map(|(x, weight)| x * scale * weight)
        .collect()
}

impl Turns {
    /// Turns pairs of numbers by an angle that depends on the position.
    fn rotate(&self, x: &mut [f32], position: usize) {
        let (cosines, sines) = (self.cosines.row(position), self.sines.row(position));
        for head in x.as_chunks_mut::<HEAD_SIZE>().0 {
            for ((pair, cosine), sine) in head
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .zip(cosines)
                .zip(sines)
            {
                let (left, right) = (pair[0], pair[1]);
                pair[0] = left * cosine - right * sine;
                pair[1] = left * sine + right * cosine;
            }
        }
    }
}

impl Layer {
    fn attend(&mut self, x: &[f32], position: usize, turns: &Turns) -> Vec<f32> {
        let mut query = self.query.times(x);
        let mut key = self.key.times(x);
        turns.rotate(&mut query, position);
        turns.rotate(&mut key, position);
        self.keys.row_mut(position).copy_from_slice(&key);
        self.values
            .row_mut(position)
            .copy_from_slice(&self.value.times(x));
        let mut mixed = vec![0.0; x.len()];
        let root = 1.0 / (HEAD_SIZE as f32).sqrt();
        for start in (0..x.len()).step_by(HEAD_SIZE) {
            let head = start..start + HEAD_SIZE;
            let mut weights: Vec<f32> = (0..=position)
                .map(|earlier| {
                    dot(&query[head.clone()], &self.keys.row(earlier)[head.clone()]) * root
                })
                .collect();
            softmax(&mut weights);
            for (earlier, weight) in weights.iter().enumerate() {
                let values = &self.values.row(earlier)[head.clone()];
                for (mixed, value) in mixed[head.clone()].iter_mut().zip(values) {
                    *mixed += weight * value;
                }
            }
        }
        self.output.times(&mixed)
    }

    /// A gated layer: the gate goes through SiLU and scales the other path.
    fn feed_forward(&self, x: &[f32]) -> Vec<f32> {
        let mut hidden = self.gate.times(x);
        for (gate, up) in hidden.iter_mut().zip(self.up.times(x)) {
            *gate = *gate / (1.0 + (-*gate).exp()) * up;
        }
        self.down.times(&hidden)
    }
}

fn softmax(scores: &mut [f32]) {
    let top = scores.iter().copied().fold(f32::MIN, f32::max);
    let mut total = 0.0;
    for score in scores.iter_mut() {
        *score = (*score - top).exp();
        total += *score;
    }
    for score in scores {
        *score /= total;
    }
}

fn best_token(scores: &[f32]) -> usize {
    let mut best = 0;
    for (i, score) in scores.iter().enumerate() {
        if *score > scores[best] {
            best = i;
        }
    }
    best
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
    let mut scores = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        scores = model.forward(*token, i);
    }
    let mut checksum = 0;
    let mut total = 0.0;
    for i in 0..count {
        let token = best_token(&scores);
        checksum = (checksum * 31 + token) % 1000000007;
        total += scores[token] as f64;
        scores = model.forward(token, prompt + i);
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    println!(
        "llama_generate dim={dim} layers={layers} prompt={prompt} new={count} checksum={checksum} scores={total:.1}"
    );
}

//! Normalises a batch of token vectors the two ways transformers do, with layer norm
//! (mean and spread) and RMS norm (size only), each with learned scales.
use ndarray::{Array1, Array3, Axis};
use std::time::Instant;

const EPSILON: f32 = 0.00001;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }

    /// `count` numbers from low to low + spread.
    fn numbers(&mut self, count: usize, low: f64, spread: f64) -> Vec<f32> {
        (0..count)
            .map(|_| (low + self.next() as f64 / 2147483647.0 * spread) as f32)
            .collect()
    }
}

struct LayerNorm {
    scale: Array1<f32>,
    bias: Array1<f32>,
}

impl LayerNorm {
    fn forward(&self, x: &Array3<f32>) -> Array3<f32> {
        let width = x.len_of(Axis(2)) as f32;
        let centered = x - &(x.sum_axis(Axis(2)) / width).insert_axis(Axis(2));
        let variance = (&centered * &centered).sum_axis(Axis(2)) / width;
        let spread = (variance + EPSILON).sqrt().insert_axis(Axis(2));
        centered / &spread * &self.scale + &self.bias
    }
}

struct RmsNorm {
    scale: Array1<f32>,
}

impl RmsNorm {
    fn forward(&self, x: &Array3<f32>) -> Array3<f32> {
        let width = x.len_of(Axis(2)) as f32;
        let size = ((x * x).sum_axis(Axis(2)) / width + EPSILON).sqrt();
        x / &size.insert_axis(Axis(2)) * &self.scale
    }
}

/// Tokens whose level and size differ from token to token.
fn make_batch(batch: usize, length: usize, width: usize, rng: &mut Rng) -> Array3<f32> {
    let mut values = Vec::with_capacity(batch * length * width);
    for _ in 0..batch * length {
        let level = rng.next() as f64 / 2147483647.0 * 4.0 - 2.0;
        let size = rng.next() as f64 / 2147483647.0 * 8.0 + 0.5;
        values.extend(rng.numbers(width, level - size / 2.0, size));
    }
    Array3::from_shape_vec((batch, length, width), values).unwrap()
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (batch, length, width) = (args[0], args[1], args[2]);
    let mut rng = Rng { state: 4021 };
    let blocks: Vec<(LayerNorm, RmsNorm)> = (0..4)
        .map(|_| {
            let layer_norm = LayerNorm {
                scale: rng.numbers(width, 0.5, 1.0).into(),
                bias: rng.numbers(width, -0.5, 1.0).into(),
            };
            let rms_norm = RmsNorm {
                scale: rng.numbers(width, 0.5, 1.0).into(),
            };
            (layer_norm, rms_norm)
        })
        .collect();
    let mut x = make_batch(batch, length, width, &mut rng);
    let started = Instant::now();
    // Each block normalises, adds the result back, and normalises again.
    for (layer_norm, rms_norm) in &blocks {
        x = &x + layer_norm.forward(&x);
        x = rms_norm.forward(&x);
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let count = x.len() as f64;
    let mean = x.iter().map(|&value| value as f64).sum::<f64>() / count;
    let size = x.iter().map(|value| (value * value) as f64).sum::<f64>() / count;
    let peak = x.iter().fold(0.0f32, |peak, value| peak.max(value.abs()));
    println!(
        "layer_norm tokens={} width={width} mean={mean:.5} size={size:.4} peak={peak:.3}",
        batch * length
    );
}

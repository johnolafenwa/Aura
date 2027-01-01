//! Runs quantized layers, as small devices do: int8 numbers times int8 weights, summed in
//! int32, then scaled back to int8 with whole-number arithmetic.
use std::time::Instant;

const SHIFT: i64 = 24;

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
    /// One row of `inputs` weights for each output.
    weights: Vec<i8>,
    bias: Vec<i32>,
    /// Each output is multiplied by multiplier / 2^SHIFT.
    multipliers: Vec<i64>,
}

impl Layer {
    fn new(inputs: usize, outputs: usize, rng: &mut Rng) -> Layer {
        let weights = (0..inputs * outputs)
            .map(|_| (rng.next() % 255 - 127) as i8)
            .collect();
        // Keeps the results of a layer about as large as its inputs.
        let usual = (1 << SHIFT) / (50 * (inputs.isqrt() as i64 + 1));
        let mut bias = Vec::new();
        let mut multipliers = Vec::new();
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

    /// Runs rows of `inputs` numbers. Results below zero become zero.
    fn forward(&self, x: &[i8]) -> Vec<i8> {
        let mut result = Vec::with_capacity(x.len() / self.inputs * self.outputs);
        for row in x.chunks_exact(self.inputs) {
            for (output, weights) in self.weights.chunks_exact(self.inputs).enumerate() {
                let mut total = self.bias[output];
                for (value, weight) in row.iter().zip(weights) {
                    total += *value as i32 * *weight as i32;
                }
                result.push(rescale(total, self.multipliers[output]));
            }
        }
        result
    }
}

fn rescale(total: i32, multiplier: i64) -> i8 {
    let scaled = (total as i64 * multiplier + (1 << (SHIFT - 1))) >> SHIFT;
    scaled.clamp(0, 127) as i8
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (rows, width, depth) = (args[0], args[1], args[2]);
    let mut rng = Rng { state: 11117 };
    // Wide and narrow layers take turns.
    let layers: Vec<Layer> = (0..depth)
        .map(|i| match i % 2 {
            0 => Layer::new(width, width / 2, &mut rng),
            _ => Layer::new(width / 2, width, &mut rng),
        })
        .collect();
    let mut x: Vec<i8> = (0..rows * width)
        .map(|_| (rng.next() % 128) as i8)
        .collect();
    let started = Instant::now();
    for layer in &layers {
        x = layer.forward(&x);
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let sum: i64 = x.iter().map(|&value| value as i64).sum();
    let zeros = x.iter().filter(|&&value| value == 0).count();
    let full = x.iter().filter(|&&value| value == 127).count();
    let checksum = x
        .iter()
        .fold(0, |sum, &value| (sum * 31 + value as i64) % 1000000007);
    println!(
        "int8_matmul rows={rows} width={width} depth={depth} sum={sum} zeros={zeros} full={full} checksum={checksum}"
    );
}

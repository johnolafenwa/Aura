//! Runs small neural network layers, each an object with float32 weights.
struct Layer {
    weights: Vec<f32>,
    bias: Vec<f32>,
    inputs: usize,
}

impl Layer {
    fn forward(&self, values: &[f32]) -> Vec<f32> {
        let mut out = Vec::new();
        for row in 0..self.bias.len() {
            let mut total = self.bias[row];
            let start = row * self.inputs;
            for k in 0..self.inputs {
                total += self.weights[start + k] * values[k];
            }
            out.push(total.max(0.0));
        }
        out
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let size = 64;
    let mut seed = 41;
    let mut layers = Vec::new();
    for _ in 0..4 {
        let mut weights = Vec::new();
        for _ in 0..size * size {
            seed = step(seed);
            weights.push((seed % 2001 - 1000) as f32 / 8000.0);
        }
        layers.push(Layer {
            weights,
            bias: vec![0.01; size],
            inputs: size,
        });
    }
    let mut total = 0.0;
    for i in 0..n {
        let mut values: Vec<f32> = (0..size as i64)
            .map(|k| ((i + k) % 10) as f32 / 10.0)
            .collect();
        for layer in &layers {
            values = layer.forward(&values);
        }
        for &value in &values {
            total += value as f64;
        }
    }
    println!("object_float32_layers n={n} total={total:.4}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

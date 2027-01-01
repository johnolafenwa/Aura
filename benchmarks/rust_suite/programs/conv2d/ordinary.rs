//! Runs a batch of pictures through three convolution layers, with stride and padding,
//! written out as plain loops.
use ndarray::{s, Array1, Array4};
use std::time::Instant;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }

    /// A number from 0 to 1.
    fn unit(&mut self) -> f64 {
        self.next() as f64 / 2147483647.0
    }
}

/// Numbers between -scale / 2 and scale / 2.
fn random_array(shape: [usize; 4], scale: f64, rng: &mut Rng) -> Array4<f32> {
    Array4::from_shape_simple_fn(shape, || ((rng.unit() - 0.5) * scale) as f32)
}

struct Conv2d {
    weights: Array4<f32>,
    bias: Array1<f32>,
    stride: usize,
    padding: usize,
}

impl Conv2d {
    fn new(
        inputs: usize,
        outputs: usize,
        size: usize,
        stride: usize,
        padding: usize,
        rng: &mut Rng,
    ) -> Conv2d {
        let scale = 4.0 / ((inputs * size * size) as f64).sqrt();
        Conv2d {
            weights: random_array([outputs, inputs, size, size], scale, rng),
            bias: Array1::from_shape_simple_fn(outputs, || ((rng.unit() - 0.5) * 0.2) as f32),
            stride,
            padding,
        }
    }

    /// From [picture, channel, row, column] to the same with new channels.
    fn forward(&self, pictures: &Array4<f32>) -> Array4<f32> {
        let x = pad(pictures, self.padding);
        let (count, _, rows, columns) = x.dim();
        let (outputs, channels, size, _) = self.weights.dim();
        let height = (rows - size) / self.stride + 1;
        let width = (columns - size) / self.stride + 1;
        let mut result = Array4::zeros((count, outputs, height, width));
        for picture in 0..count {
            for output in 0..outputs {
                for row in 0..height {
                    for column in 0..width {
                        let top = row * self.stride;
                        let left = column * self.stride;
                        let mut total = self.bias[output];
                        for channel in 0..channels {
                            for i in 0..size {
                                for j in 0..size {
                                    total += x[[picture, channel, top + i, left + j]]
                                        * self.weights[[output, channel, i, j]];
                                }
                            }
                        }
                        result[[picture, output, row, column]] = total;
                    }
                }
            }
        }
        result
    }
}

/// Puts `padding` zeros around every channel.
fn pad(x: &Array4<f32>, padding: usize) -> Array4<f32> {
    let (count, channels, rows, columns) = x.dim();
    let mut padded = Array4::zeros((count, channels, rows + 2 * padding, columns + 2 * padding));
    padded
        .slice_mut(s![
            ..,
            ..,
            padding..padding + rows,
            padding..padding + columns
        ])
        .assign(x);
    padded
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (count, size) = (args[0], args[1]);
    let mut rng = Rng { state: 7541 };
    let layers = [
        Conv2d::new(3, 16, 3, 1, 1, &mut rng),
        Conv2d::new(16, 32, 5, 2, 2, &mut rng),
        Conv2d::new(32, 32, 3, 2, 0, &mut rng),
    ];
    let mut x = random_array([count, 3, size, size], 2.0, &mut rng);
    let started = Instant::now();
    for layer in &layers {
        x = layer.forward(&x).mapv(|value| value.max(0.0));
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let first = x.slice(s![0, .., .., ..]);
    let total = |values: &mut dyn Iterator<Item = &f32>| values.map(|&v| v as f64).sum::<f64>();
    println!(
        "conv2d pictures={count} size={size} side={} mean={:.5} first={:.5} square={:.5} peak={:.3}",
        x.dim().2,
        total(&mut x.iter()) / x.len() as f64,
        total(&mut first.iter()) / first.len() as f64,
        x.iter().map(|value| (value * value) as f64).sum::<f64>() / x.len() as f64,
        x.iter().fold(0.0f32, |peak, &value| peak.max(value))
    );
}

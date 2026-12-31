//! Runs a batch of pictures through three convolution layers, with stride and padding.
//!
//! The numbers under every window become a column of a matrix, and the gemm crate
//! multiplies it by the weights.
use gemm::{gemm, Parallelism};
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

/// `count` numbers between -scale / 2 and scale / 2.
fn numbers(count: usize, scale: f64, rng: &mut Rng) -> Vec<f32> {
    (0..count)
        .map(|_| ((rng.unit() - 0.5) * scale) as f32)
        .collect()
}

struct Conv2d {
    weights: Vec<f32>,
    bias: Vec<f32>,
    inputs: usize,
    outputs: usize,
    size: usize,
    stride: usize,
    padding: usize,
}

impl Conv2d {
    fn new([inputs, outputs, size, stride, padding]: [usize; 5], rng: &mut Rng) -> Conv2d {
        let window = inputs * size * size;
        let scale = 4.0 / (window as f64).sqrt();
        Conv2d {
            weights: numbers(outputs * window, scale, rng),
            bias: numbers(outputs, 0.2, rng),
            inputs,
            outputs,
            size,
            stride,
            padding,
        }
    }

    /// Runs one square picture. `columns` and `out` are used again for the next one.
    fn forward(&self, x: &[f32], side: usize, columns: &mut Vec<f32>, out: &mut Vec<f32>) -> usize {
        let new_side = (side + 2 * self.padding - self.size) / self.stride + 1;
        let places = new_side * new_side;
        columns.clear();
        for channel in x.chunks_exact(side * side) {
            for i in 0..self.size {
                for j in 0..self.size {
                    self.gather(channel, side, new_side, i, j, columns);
                }
            }
        }
        out.clear();
        for &bias in &self.bias {
            out.resize(out.len() + places, bias);
        }
        let window = self.inputs * self.size * self.size;
        let shape = [self.outputs, window, places];
        multiply(
            out,
            true,
            1.0,
            (&self.weights, 1, window),
            (columns, 1, places),
            shape,
        );
        for value in out.iter_mut() {
            *value = value.max(0.0);
        }
        new_side
    }

    /// Adds the number at (i, j) of every window of a channel, in window order.
    fn gather(
        &self,
        channel: &[f32],
        side: usize,
        new_side: usize,
        i: usize,
        j: usize,
        columns: &mut Vec<f32>,
    ) {
        // Windows before `low` and from `high` on have this number in the padding.
        let low = |at: usize| self.padding.saturating_sub(at).div_ceil(self.stride);
        let high = |at: usize| {
            (side + self.padding - at)
                .div_ceil(self.stride)
                .min(new_side)
        };
        for row in 0..new_side {
            if row < low(i) || row >= high(i) {
                columns.resize(columns.len() + new_side, 0.0);
                continue;
            }
            let line = &channel[(row * self.stride + i - self.padding) * side..][..side];
            let (low, high) = (low(j), high(j));
            columns.resize(columns.len() + low, 0.0);
            let line = &line[low * self.stride + j - self.padding..];
            if self.stride == 1 {
                columns.extend_from_slice(&line[..high - low]);
            } else {
                columns.extend(line.iter().step_by(self.stride).take(high - low));
            }
            columns.resize(columns.len() + new_side - high, 0.0);
        }
    }
}

/// A block of numbers, and the steps to the next column and the next row.
type Block<'a> = (&'a [f32], usize, usize);

/// out = keep * out + factor * left * right, with rows of `out` next to each other.
fn multiply(
    out: &mut [f32],
    keep: bool,
    factor: f32,
    (left, left_column, left_row): Block,
    (right, right_column, right_row): Block,
    [rows, inner, columns]: [usize; 3],
) {
    let last = |column, row, rows, columns| column * (columns - 1) + row * (rows - 1);
    assert!(out.len() == rows * columns);
    assert!(last(left_column, left_row, rows, inner) < left.len());
    assert!(last(right_column, right_row, inner, columns) < right.len());
    // SAFETY: the asserts keep every step inside its block.
    unsafe {
        gemm(
            rows,
            columns,
            inner,
            out.as_mut_ptr(),
            1,
            columns as isize,
            keep,
            left.as_ptr(),
            left_column as isize,
            left_row as isize,
            right.as_ptr(),
            right_column as isize,
            right_row as isize,
            1.0,
            factor,
            false,
            false,
            false,
            Parallelism::None,
        );
    }
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (count, size) = (args[0], args[1]);
    let mut rng = Rng { state: 7541 };
    let layers = [[3, 16, 3, 1, 1], [16, 32, 5, 2, 2], [32, 32, 3, 2, 0]]
        .map(|shape| Conv2d::new(shape, &mut rng));
    let pictures = numbers(count * 3 * size * size, 2.0, &mut rng);
    let started = Instant::now();
    let (mut columns, mut x, mut next) = (Vec::new(), Vec::new(), Vec::new());
    let mut result = Vec::new();
    let mut side = size;
    for picture in pictures.chunks_exact(3 * size * size) {
        side = layers[0].forward(picture, size, &mut columns, &mut x);
        for layer in &layers[1..] {
            side = layer.forward(&x, side, &mut columns, &mut next);
            std::mem::swap(&mut x, &mut next);
        }
        result.extend_from_slice(&x);
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let (mut total, mut first, mut square, mut peak) = (0.0, 0.0, 0.0, 0.0f32);
    for (at, picture) in result.chunks_exact(result.len() / count).enumerate() {
        let sum: f64 = picture.iter().map(|&value| value as f64).sum();
        if at == 0 {
            first = sum;
        }
        total += sum;
        square += picture
            .iter()
            .map(|value| (value * value) as f64)
            .sum::<f64>();
        peak = picture.iter().fold(peak, |peak, &value| peak.max(value));
    }
    println!(
        "conv2d pictures={count} size={size} side={side} mean={:.5} first={:.5} square={:.5} peak={peak:.3}",
        total / result.len() as f64,
        first * count as f64 / result.len() as f64,
        square / result.len() as f64
    );
}

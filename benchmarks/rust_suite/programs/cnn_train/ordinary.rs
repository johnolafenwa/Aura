//! Trains a small convolutional network to read noisy pictures of digits, then counts how
//! many new pictures it reads right.
use ndarray::{s, Array1, Array2, Array4, ArrayD, Axis, Dimension, Zip};
use std::time::Instant;

const SIDE: usize = 16;
const CLASSES: usize = 10;
const SPEED: f32 = 0.05;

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
fn random_matrix(rows: usize, columns: usize, scale: f64, rng: &mut Rng) -> Array2<f32> {
    Array2::from_shape_simple_fn((rows, columns), || ((rng.unit() - 0.5) * scale) as f32)
}

struct Pictures {
    /// [picture, row, column, 1]
    pixels: Array4<f32>,
    labels: Vec<usize>,
}

/// Which bars of a seven bar display light up for a digit. Bit 0 is the top bar, the next
/// ones go round clockwise, and bit 6 is the middle bar.
const BARS: [u8; CLASSES] = [63, 6, 91, 79, 102, 109, 125, 7, 127, 111];

fn is_lit(digit: usize, row: usize, column: usize) -> bool {
    if row > 8 || column > 4 {
        return false;
    }
    let bar = |bit: u8| BARS[digit] >> bit & 1 == 1;
    (row == 0 && bar(0))
        || (row == 8 && bar(3))
        || (row == 4 && bar(6))
        || (column == 4 && (row <= 4 && bar(1) || row >= 4 && bar(2)))
        || (column == 0 && (row >= 4 && bar(4) || row <= 4 && bar(5)))
}

/// Digits at random places, with noise on every pixel.
fn make_pictures(count: usize, rng: &mut Rng) -> Pictures {
    let mut pixels = Array4::zeros((count, SIDE, SIDE, 1));
    let mut labels = Vec::with_capacity(count);
    for mut picture in pixels.outer_iter_mut() {
        let digit = rng.next() as usize % CLASSES;
        let top = rng.next() as usize % 4;
        let left = rng.next() as usize % 4;
        for ((row, column, _), pixel) in picture.indexed_iter_mut() {
            let lit = row >= top && column >= left && is_lit(digit, row - top, column - left);
            let light = if lit { 1.0 } else { 0.0 };
            *pixel = (light + 0.5 * rng.unit()) as f32;
        }
        labels.push(digit);
    }
    Pictures { pixels, labels }
}

/// Views the numbers of `x` in another shape.
fn reshape<D: Dimension, S: ndarray::ShapeArg>(
    x: ndarray::Array<f32, D>,
    shape: S,
) -> ndarray::Array<f32, S::Dim> {
    x.into_shape_with_order(shape).unwrap()
}

/// A convolution with a 3 by 3 window and one ring of zeros around the picture.
struct Conv {
    weights: Array2<f32>,
    bias: Array1<f32>,
}

impl Conv {
    fn new(inputs: usize, outputs: usize, scale: f64, rng: &mut Rng) -> Conv {
        Conv {
            weights: random_matrix(9 * inputs, outputs, scale, rng),
            bias: Array1::zeros(outputs),
        }
    }

    fn forward(&self, windows: &Array2<f32>, x: &Array4<f32>) -> Array4<f32> {
        let (count, height, width, _) = x.dim();
        let mut flat = windows.dot(&self.weights) + &self.bias;
        flat.mapv_inplace(|value| value.max(0.0));
        reshape(flat, (count, height, width, self.bias.len()))
    }

    /// Returns the slopes of the inputs and moves the weights.
    fn backward(
        &mut self,
        windows: &Array2<f32>,
        x: &Array4<f32>,
        values: &Array4<f32>,
        mut slopes: Array4<f32>,
    ) -> Array4<f32> {
        Zip::from(&mut slopes).and(values).for_each(|slope, value| {
            if *value <= 0.0 {
                *slope = 0.0;
            }
        });
        let flat = reshape(slopes, (windows.nrows(), self.bias.len()));
        let before = add_windows(flat.dot(&self.weights.t()), x);
        self.weights.scaled_add(-SPEED, &windows.t().dot(&flat));
        self.bias.scaled_add(-SPEED, &flat.sum_axis(Axis(0)));
        before
    }
}

/// One row for each place, with the 9 pixels around it.
fn take_windows(x: &Array4<f32>) -> Array2<f32> {
    let (count, height, width, channels) = x.dim();
    let mut padded = Array4::zeros((count, height + 2, width + 2, channels));
    padded
        .slice_mut(s![.., 1..=height, 1..=width, ..])
        .assign(x);
    let mut windows = ArrayD::zeros(vec![count, height, width, 9, channels]);
    for i in 0..3 {
        for j in 0..3 {
            windows
                .slice_mut(s![.., .., .., 3 * i + j, ..])
                .assign(&padded.slice(s![.., i..i + height, j..j + width, ..]));
        }
    }
    reshape(windows, (count * height * width, 9 * channels))
}

/// Adds the slopes of the windows up into the slopes of the pixels.
fn add_windows(slopes: Array2<f32>, x: &Array4<f32>) -> Array4<f32> {
    let (count, height, width, channels) = x.dim();
    let windows = reshape(slopes, (count, height, width, 9, channels));
    let mut padded = Array4::zeros((count, height + 2, width + 2, channels));
    for i in 0..3 {
        for j in 0..3 {
            let mut part = padded.slice_mut(s![.., i..i + height, j..j + width, ..]);
            part += &windows.slice(s![.., .., .., 3 * i + j, ..]);
        }
    }
    padded.slice(s![.., 1..=height, 1..=width, ..]).to_owned()
}

/// The largest of every 2 by 2 square.
fn pool(x: &Array4<f32>) -> Array4<f32> {
    let (count, height, width, channels) = x.dim();
    let mut best = Array4::from_elem((count, height / 2, width / 2, channels), f32::MIN);
    for i in 0..2 {
        for j in 0..2 {
            Zip::from(&mut best)
                .and(&x.slice(s![.., i..;2, j..;2, ..]))
                .for_each(|best, value| *best = best.max(*value));
        }
    }
    best
}

/// Only the largest pixel of a square gets a slope.
fn pool_back(x: &Array4<f32>, best: &Array4<f32>, slopes: &Array4<f32>) -> Array4<f32> {
    let mut before = Array4::zeros(x.dim());
    for i in 0..2 {
        for j in 0..2 {
            Zip::from(&mut before.slice_mut(s![.., i..;2, j..;2, ..]))
                .and(&x.slice(s![.., i..;2, j..;2, ..]))
                .and(best)
                .and(slopes)
                .for_each(|before, value, best, slope| {
                    if value == best {
                        *before = *slope;
                    }
                });
        }
    }
    before
}

struct Network {
    first: Conv,
    second: Conv,
    weights: Array2<f32>,
    bias: Array1<f32>,
}

impl Network {
    fn scores(&self, pixels: &Array4<f32>) -> Array2<f32> {
        let a = pool(&self.first.forward(&take_windows(pixels), pixels));
        let b = pool(&self.second.forward(&take_windows(&a), &a));
        reshape(b, (pixels.dim().0, self.weights.nrows())).dot(&self.weights) + &self.bias
    }

    /// One step on one batch. Returns the mean cross-entropy.
    fn learn(&mut self, pixels: &Array4<f32>, labels: &[usize]) -> f64 {
        let windows_a = take_windows(pixels);
        let a = self.first.forward(&windows_a, pixels);
        let pooled_a = pool(&a);
        let windows_b = take_windows(&pooled_a);
        let b = self.second.forward(&windows_b, &pooled_a);
        let pooled_b = pool(&b);
        let flat = pooled_b
            .to_shape((labels.len(), self.weights.nrows()))
            .unwrap();
        let mut slopes = flat.dot(&self.weights) + &self.bias;
        softmax(&mut slopes);
        let mut loss = 0.0;
        for (mut row, &label) in slopes.outer_iter_mut().zip(labels) {
            loss -= (row[label] as f64).ln();
            row[label] -= 1.0;
        }
        slopes /= labels.len() as f32;

        let d_flat = slopes.dot(&self.weights.t());
        self.weights.scaled_add(-SPEED, &flat.t().dot(&slopes));
        self.bias.scaled_add(-SPEED, &slopes.sum_axis(Axis(0)));
        let d_b = pool_back(&b, &pooled_b, &reshape(d_flat, pooled_b.dim()));
        let d_a = self.second.backward(&windows_b, &pooled_a, &b, d_b);
        let d_a = pool_back(&a, &pooled_a, &d_a);
        self.first.backward(&windows_a, pixels, &a, d_a);
        loss / labels.len() as f64
    }
}

fn softmax(scores: &mut Array2<f32>) {
    for mut row in scores.outer_iter_mut() {
        let peak = row.fold(f32::MIN, |peak, &score| peak.max(score));
        row.mapv_inplace(|score| (score - peak).exp());
        let total = row.sum();
        row /= total;
    }
}

fn count_right(scores: &Array2<f32>, labels: &[usize]) -> usize {
    let mut right = 0;
    for (row, &label) in scores.outer_iter().zip(labels) {
        let mut best = 0;
        for (label, &score) in row.iter().enumerate() {
            if score > row[best] {
                best = label;
            }
        }
        right += (best == label) as usize;
    }
    right
}

fn square_sum(x: &Array2<f32>) -> f64 {
    x.iter().map(|value| (value * value) as f64).sum()
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (count, batches, epochs) = (args[0], args[1], args[2]);
    let mut rng = Rng { state: 23011 };
    let training: Vec<Pictures> = (0..batches)
        .map(|_| make_pictures(count, &mut rng))
        .collect();
    let tests = make_pictures(128, &mut rng);
    let mut network = Network {
        first: Conv::new(1, 8, 1.0, &mut rng),
        second: Conv::new(8, 16, 0.4, &mut rng),
        weights: random_matrix(256, CLASSES, 0.2, &mut rng),
        bias: Array1::zeros(CLASSES),
    };
    let started = Instant::now();
    let mut losses = Vec::with_capacity(epochs);
    for _ in 0..epochs {
        let mut total = 0.0;
        for batch in &training {
            total += network.learn(&batch.pixels, &batch.labels);
        }
        losses.push(total / batches as f64);
    }
    let right = count_right(&network.scores(&tests.pixels), &tests.labels);
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let size = square_sum(&network.first.weights)
        + square_sum(&network.second.weights)
        + square_sum(&network.weights);
    println!(
        "cnn_train pictures={count} batches={batches} epochs={epochs} first={:.4} last={:.3} right={right} size={size:.2}",
        losses[0],
        losses[epochs - 1]
    );
}

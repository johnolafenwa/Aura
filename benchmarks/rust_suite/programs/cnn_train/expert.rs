//! Trains a small convolutional network to read noisy pictures of digits, then counts how
//! many new pictures it reads right.
//!
//! The pixels around each place become a row of a matrix, and the gemm crate multiplies it
//! by the weights. Every buffer is used again for the next batch.
use gemm::{gemm, Parallelism};
use multiversion::multiversion;
use std::time::Instant;

const SIDE: usize = 16;
const CLASSES: usize = 10;
const FLAT: usize = 256;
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

/// `count` numbers between -scale / 2 and scale / 2.
fn numbers(count: usize, scale: f64, rng: &mut Rng) -> Vec<f32> {
    (0..count)
        .map(|_| ((rng.unit() - 0.5) * scale) as f32)
        .collect()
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

struct Pictures {
    pixels: Vec<f32>,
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
    let mut pixels = Vec::with_capacity(count * SIDE * SIDE);
    let mut labels = Vec::with_capacity(count);
    for _ in 0..count {
        let digit = rng.next() as usize % CLASSES;
        let top = rng.next() as usize % 4;
        let left = rng.next() as usize % 4;
        for row in 0..SIDE {
            for column in 0..SIDE {
                let lit = row >= top && column >= left && is_lit(digit, row - top, column - left);
                let light = if lit { 1.0 } else { 0.0 };
                pixels.push((light + 0.5 * rng.unit()) as f32);
            }
        }
        labels.push(digit);
    }
    Pictures { pixels, labels }
}

/// A convolution with a 3 by 3 window and a ring of zeros around the picture, then the
/// largest of every 2 by 2 square. It holds its numbers for one batch.
struct Conv {
    side: usize,
    inputs: usize,
    outputs: usize,
    weights: Vec<f32>,
    bias: Vec<f32>,
    windows: Vec<f32>,
    values: Vec<f32>,
    pooled: Vec<f32>,
    slopes: Vec<f32>,
    window_slopes: Vec<f32>,
}

impl Conv {
    fn new(side: usize, inputs: usize, outputs: usize, scale: f64, rng: &mut Rng) -> Conv {
        Conv {
            side,
            inputs,
            outputs,
            weights: numbers(9 * inputs * outputs, scale, rng),
            bias: vec![0.0; outputs],
            windows: Vec::new(),
            values: Vec::new(),
            pooled: Vec::new(),
            slopes: Vec::new(),
            window_slopes: Vec::new(),
        }
    }

    fn forward(&mut self, x: &[f32]) {
        let places = x.len() / self.inputs;
        let window = 9 * self.inputs;
        self.windows.resize(places * window, 0.0);
        take_windows(x, &mut self.windows, self.side, self.inputs);
        self.values.resize(places * self.outputs, 0.0);
        multiply(
            &mut self.values,
            false,
            1.0,
            (&self.windows, 1, window),
            (&self.weights, 1, self.outputs),
            [places, window, self.outputs],
        );
        self.pooled.resize(places / 4 * self.outputs, 0.0);
        finish(&mut self.values, &self.bias);
        pool(&self.values, &mut self.pooled, self.side, self.outputs);
    }

    /// Moves the weights down the slopes of the pooled values. The slopes of the inputs
    /// are worked out first, if there is room for them.
    fn backward(&mut self, d_pooled: &[f32], before: Option<&mut Vec<f32>>) {
        let (inputs, outputs, window) = (self.inputs, self.outputs, 9 * self.inputs);
        let places = self.values.len() / outputs;
        self.slopes.resize(self.values.len(), 0.0);
        spread(
            &self.values,
            &self.pooled,
            d_pooled,
            &mut self.slopes,
            self.side,
            outputs,
        );
        let slopes = (&self.slopes[..], 1, outputs);
        if let Some(before) = before {
            self.window_slopes.resize(places * window, 0.0);
            let turned = (&self.weights[..], outputs, 1);
            let shape = [places, outputs, window];
            multiply(&mut self.window_slopes, false, 1.0, slopes, turned, shape);
            before.clear();
            before.resize(places * inputs, 0.0);
            add_windows(&self.window_slopes, before, self.side, inputs);
        }
        multiply(
            &mut self.weights,
            true,
            -SPEED,
            (&self.windows, window, 1),
            slopes,
            [window, places, outputs],
        );
        step_down(&mut self.bias, &self.slopes);
    }
}

/// Calls `visit` with each window row that lies inside the picture: where it starts in
/// the pixels, where it starts in the windows, and how long it is.
#[inline(always)]
fn each_run(
    places: usize,
    side: usize,
    channels: usize,
    mut visit: impl FnMut(usize, usize, usize),
) {
    for place in 0..places {
        let (row, column) = (place / side % side, place % side);
        let skipped = (column == 0) as usize;
        let width = 3 - skipped - (column + 1 == side) as usize;
        for i in 0..3 {
            if row + i == 0 || row + i > side {
                continue;
            }
            let from = (place + i * side + skipped - side - 1) * channels;
            let to = (place * 9 + i * 3 + skipped) * channels;
            visit(from, to, width * channels);
        }
    }
}

/// One row for each place, with the 9 pixels around it. Pixels outside the picture are
/// never written, so they stay 0.
fn take_windows(x: &[f32], windows: &mut [f32], side: usize, channels: usize) {
    each_run(x.len() / channels, side, channels, |from, to, length| {
        windows[to..to + length].copy_from_slice(&x[from..from + length]);
    });
}

/// Adds the slopes of the windows up into the slopes of the pixels.
fn add_windows(windows: &[f32], x: &mut [f32], side: usize, channels: usize) {
    each_run(x.len() / channels, side, channels, |from, to, length| {
        let run = &windows[to..to + length];
        for (total, value) in x[from..from + length].iter_mut().zip(run) {
            *total += value;
        }
    });
}

/// Adds the bias, and makes numbers below zero zero.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn finish(values: &mut [f32], bias: &[f32]) {
    for row in values.chunks_exact_mut(bias.len()) {
        for (value, bias) in row.iter_mut().zip(bias) {
            *value = (*value + bias).max(0.0);
        }
    }
}

/// Subtracts every row of slopes from the bias.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn step_down(bias: &mut [f32], slopes: &[f32]) {
    for row in slopes.chunks_exact(bias.len()) {
        for (bias, slope) in bias.iter_mut().zip(row) {
            *bias -= SPEED * slope;
        }
    }
}

#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn pool(x: &[f32], best: &mut [f32], side: usize, channels: usize) {
    let line = side * channels;
    let pairs = x
        .chunks_exact(2 * line)
        .zip(best.chunks_exact_mut(line / 2));
    for (pair, best) in pairs {
        let (upper, lower) = pair.split_at(line);
        let squares = upper
            .chunks_exact(2 * channels)
            .zip(lower.chunks_exact(2 * channels));
        for (best, (upper, lower)) in best.chunks_exact_mut(channels).zip(squares) {
            let (a, b) = upper.split_at(channels);
            let (c, d) = lower.split_at(channels);
            for (best, (((a, b), c), d)) in best.iter_mut().zip(a.iter().zip(b).zip(c).zip(d)) {
                *best = a.max(*b).max(c.max(*d));
            }
        }
    }
}

/// Gives the slope of a square to its largest value, and nothing to zeros.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn spread(x: &[f32], best: &[f32], slopes: &[f32], out: &mut [f32], side: usize, channels: usize) {
    let line = side * channels;
    for (at, (x, out)) in x
        .chunks_exact(line)
        .zip(out.chunks_exact_mut(line))
        .enumerate()
    {
        let start = at / 2 * line / 2;
        let squares = best[start..][..line / 2]
            .chunks_exact(channels)
            .zip(slopes[start..][..line / 2].chunks_exact(channels));
        let pairs = x
            .chunks_exact(2 * channels)
            .zip(out.chunks_exact_mut(2 * channels));
        for ((best, slopes), (x, out)) in squares.zip(pairs) {
            for (x, out) in x.chunks_exact(channels).zip(out.chunks_exact_mut(channels)) {
                for ((out, x), (best, slope)) in out.iter_mut().zip(x).zip(best.iter().zip(slopes))
                {
                    *out = if *x == *best && *x > 0.0 { *slope } else { 0.0 };
                }
            }
        }
    }
}

struct Network {
    first: Conv,
    second: Conv,
    weights: Vec<f32>,
    bias: Vec<f32>,
    /// The scores of the last batch, and then their slopes.
    scores: Vec<f32>,
    d_second: Vec<f32>,
    d_first: Vec<f32>,
}

impl Network {
    fn forward(&mut self, pixels: &[f32]) {
        self.first.forward(pixels);
        self.second.forward(&self.first.pooled);
        let rows = self.second.pooled.len() / FLAT;
        self.scores.resize(rows * CLASSES, 0.0);
        multiply(
            &mut self.scores,
            false,
            1.0,
            (&self.second.pooled, 1, FLAT),
            (&self.weights, 1, CLASSES),
            [rows, FLAT, CLASSES],
        );
        for row in self.scores.as_chunks_mut::<CLASSES>().0 {
            for (score, bias) in row.iter_mut().zip(&self.bias) {
                *score += bias;
            }
        }
    }

    /// One step on one batch. Returns the mean cross-entropy.
    fn learn(&mut self, pixels: &[f32], labels: &[usize]) -> f64 {
        self.forward(pixels);
        let rows = labels.len();
        let mut loss = 0.0;
        for (row, &label) in self
            .scores
            .as_chunks_mut::<CLASSES>()
            .0
            .iter_mut()
            .zip(labels)
        {
            let peak = row.iter().fold(f32::MIN, |peak, &score| peak.max(score));
            let mut total = 0.0;
            for score in row.iter_mut() {
                *score = (*score - peak).exp();
                total += *score;
            }
            loss -= ((row[label] / total) as f64).ln();
            for score in row.iter_mut() {
                *score /= total * rows as f32;
            }
            row[label] -= 1.0 / rows as f32;
        }

        let slopes = (&self.scores[..], 1, CLASSES);
        self.d_second.resize(rows * FLAT, 0.0);
        multiply(
            &mut self.d_second,
            false,
            1.0,
            slopes,
            (&self.weights, CLASSES, 1),
            [rows, CLASSES, FLAT],
        );
        multiply(
            &mut self.weights,
            true,
            -SPEED,
            (&self.second.pooled, FLAT, 1),
            slopes,
            [FLAT, rows, CLASSES],
        );
        step_down(&mut self.bias, &self.scores);
        self.second
            .backward(&self.d_second, Some(&mut self.d_first));
        self.first.backward(&self.d_first, None);
        loss / rows as f64
    }
}

fn count_right(scores: &[f32], labels: &[usize]) -> usize {
    let mut right = 0;
    for (row, &label) in scores.as_chunks::<CLASSES>().0.iter().zip(labels) {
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

fn square_sum(x: &[f32]) -> f64 {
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
        first: Conv::new(SIDE, 1, 8, 1.0, &mut rng),
        second: Conv::new(SIDE / 2, 8, 16, 0.4, &mut rng),
        weights: numbers(FLAT * CLASSES, 0.2, &mut rng),
        bias: vec![0.0; CLASSES],
        scores: Vec::new(),
        d_second: Vec::new(),
        d_first: Vec::new(),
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
    network.forward(&tests.pixels);
    let right = count_right(&network.scores, &tests.labels);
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

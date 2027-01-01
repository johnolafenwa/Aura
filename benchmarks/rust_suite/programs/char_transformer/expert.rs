//! Trains a transformer with one block to guess the next letter of a text. The slopes of
//! every step are written out by hand.
//!
//! The gemm crate multiplies into buffers that are used again, and the rest is one pass
//! over each row in lanes.
use gemm::{gemm, Parallelism};
use multiversion::multiversion;
use std::time::Instant;

const LETTERS: usize = 27;
const LENGTH: usize = 32;
const HEADS: usize = 4;
const SPEED: f32 = 0.2;
const LANES: usize = 16;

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

fn make_text(count: usize, rng: &mut Rng) -> Vec<u8> {
    let words: Vec<Vec<u8>> = (0..60)
        .map(|_| {
            let size = 2 + rng.next() % 5;
            (0..size).map(|_| 1 + (rng.next() % 26) as u8).collect()
        })
        .collect();
    let mut text = Vec::with_capacity(count + 8);
    while text.len() < count {
        let number = rng.next();
        text.extend_from_slice(&words[(number % (1 + rng.next() % 60)) as usize]);
        text.push(0);
    }
    text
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

/// exp for x <= 80, with the polynomial from Cephes. It has no branch, so that loops
/// over it turn into vector code.
#[inline(always)]
fn exp(x: f32) -> f32 {
    let x = x.max(-87.0);
    let shifted = x * std::f32::consts::LOG2_E + 12582912.0;
    let n = shifted - 12582912.0;
    let r = x - n * 0.693_359_4 + n * 2.121_944_4e-4;
    let p = 1.987_569_1e-4;
    let p = p * r + 1.398_199_9e-3;
    let p = p * r + 8.333_452e-3;
    let p = p * r + 4.166_579_6e-2;
    let p = p * r + 1.666_666_5e-1;
    let p = p * r + 0.5;
    let y = p * r * r + r + 1.0;
    y * f32::from_bits(shifted.to_bits().wrapping_sub(0x4b40_0000 - 127) << 23)
}

/// The sum of f of each number, in lanes.
#[inline(always)]
fn sum(values: &[f32], f: impl Fn(f32) -> f32) -> f32 {
    let mut lanes = [0.0f32; LANES];
    let (chunks, rest) = values.as_chunks::<LANES>();
    for chunk in chunks {
        for lane in 0..LANES {
            lanes[lane] += f(chunk[lane]);
        }
    }
    lanes.iter().sum::<f32>() + rest.iter().map(|&value| f(value)).sum::<f32>()
}

/// Gives every row a mean of 0 and a spread of 1, and keeps 1 / spread.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn normalise(x: &[f32], width: usize, values: &mut [f32], factors: &mut [f32]) {
    let rows = x.chunks_exact(width).zip(values.chunks_exact_mut(width));
    for ((x, values), factor) in rows.zip(factors) {
        let mean = sum(x, |value| value) / width as f32;
        let variance = sum(x, |value| (value - mean) * (value - mean)) / width as f32;
        *factor = 1.0 / (variance + 0.00001).sqrt();
        for (value, x) in values.iter_mut().zip(x) {
            *value = (x - mean) * *factor;
        }
    }
}

/// Adds the slopes of the rows before they were normalised to `total`.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn normalise_back(
    slopes: &[f32],
    width: usize,
    values: &[f32],
    factors: &[f32],
    total: &mut [f32],
) {
    let rows = slopes.chunks_exact(width).zip(values.chunks_exact(width));
    for (((slopes, values), factor), total) in rows.zip(factors).zip(total.chunks_exact_mut(width))
    {
        let mean = sum(slopes, |slope| slope) / width as f32;
        let mut lanes = [0.0f32; LANES];
        for (slopes, values) in slopes.chunks(LANES).zip(values.chunks(LANES)) {
            for lane in 0..slopes.len() {
                lanes[lane] += slopes[lane] * values[lane];
            }
        }
        let along = lanes.iter().sum::<f32>() / width as f32;
        for ((total, slope), value) in total.iter_mut().zip(slopes).zip(values) {
            *total += (slope - mean - value * along) * factor;
        }
    }
}

/// Softmax over the first `seen(row)` numbers of each row. The others become zero.
#[inline(always)]
fn softmax(scores: &mut [f32], width: usize, seen: impl Fn(usize) -> usize) {
    for (row, scores) in scores.chunks_exact_mut(width).enumerate() {
        let (scores, hidden) = scores.split_at_mut(seen(row));
        hidden.fill(0.0);
        let largest = scores
            .iter()
            .fold(f32::MIN, |a, &b| if b > a { b } else { a });
        for score in scores.iter_mut() {
            *score = exp(*score - largest);
        }
        let factor = 1.0 / sum(scores, |weight| weight);
        for weight in scores {
            *weight *= factor;
        }
    }
}

#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn softmax_attention(scores: &mut [f32]) {
    softmax(scores, LENGTH, |row| row + 1);
}

/// Turns scores into their slopes and returns the sum of the losses.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn cross_entropy(scores: &mut [f32], targets: &[u8]) -> f64 {
    softmax(scores, LETTERS, |_| LETTERS);
    let factor = 1.0 / targets.len() as f32;
    let mut loss = 0.0;
    for (row, &target) in scores.as_chunks_mut::<LETTERS>().0.iter_mut().zip(targets) {
        loss -= (row[target as usize] as f64).ln();
        row[target as usize] -= 1.0;
        for value in row {
            *value *= factor;
        }
    }
    loss
}

/// The slopes of the attention weights become those of the scores.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn attention_back(slopes: &mut [f32], weights: &[f32], scale: f32) {
    for (slopes, weights) in slopes
        .as_chunks_mut::<LENGTH>()
        .0
        .iter_mut()
        .zip(weights.as_chunks::<LENGTH>().0)
    {
        let mut lanes = [0.0f32; LENGTH];
        for i in 0..LENGTH {
            lanes[i] = slopes[i] * weights[i];
        }
        let average: f32 = lanes.iter().sum();
        for (slope, weight) in slopes.iter_mut().zip(weights) {
            *slope = weight * (*slope - average) * scale;
        }
    }
}

#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn relu(values: &mut [f32], bias: &[f32]) {
    for row in values.chunks_exact_mut(bias.len()) {
        for (value, bias) in row.iter_mut().zip(bias) {
            *value = (*value + bias).max(0.0);
        }
    }
}

/// Drops the slopes of the zeros and takes a step with the bias.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn relu_back(slopes: &mut [f32], values: &[f32], bias: &mut [f32]) {
    let width = bias.len();
    for (slopes, values) in slopes
        .chunks_exact_mut(width)
        .zip(values.chunks_exact(width))
    {
        for ((slope, value), bias) in slopes.iter_mut().zip(values).zip(bias.iter_mut()) {
            *slope = if *value > 0.0 { *slope } else { 0.0 };
            *bias -= SPEED * *slope;
        }
    }
}

/// target += factor * row
#[inline(always)]
fn add(target: &mut [f32], factor: f32, row: &[f32]) {
    for (target, value) in target.iter_mut().zip(row) {
        *target += factor * value;
    }
}

struct Transformer {
    width: usize,
    letters: Vec<f32>,
    places: Vec<f32>,
    /// Query, key and value.
    inward: [Vec<f32>; 3],
    output: Vec<f32>,
    widen: Vec<f32>,
    bias: Vec<f32>,
    narrow: Vec<f32>,
    scores: Vec<f32>,
}

/// Room for the numbers of one step.
struct Room {
    x: Vec<f32>,
    normals: [Vec<f32>; 3],
    factors: [Vec<f32>; 3],
    parts: [Vec<f32>; 3],
    attention: Vec<f32>,
    mixed: Vec<f32>,
    hidden: Vec<f32>,
    d_scores: Vec<f32>,
    d_x: Vec<f32>,
    d_normal: Vec<f32>,
    d_hidden: Vec<f32>,
    d_mixed: Vec<f32>,
    d_parts: [Vec<f32>; 3],
}

impl Room {
    fn new(rows: usize, width: usize) -> Room {
        let whole = || vec![0.0; rows * width];
        Room {
            x: whole(),
            normals: std::array::from_fn(|_| whole()),
            factors: std::array::from_fn(|_| vec![0.0; rows]),
            parts: std::array::from_fn(|_| whole()),
            attention: vec![0.0; rows * HEADS * LENGTH],
            mixed: whole(),
            hidden: vec![0.0; rows * 4 * width],
            d_scores: vec![0.0; rows * LETTERS],
            d_x: whole(),
            d_normal: whole(),
            d_hidden: vec![0.0; rows * 4 * width],
            d_mixed: whole(),
            d_parts: std::array::from_fn(|_| whole()),
        }
    }
}

/// out = keep * out + x * weight, for rows of `inputs` numbers.
fn forward(out: &mut [f32], keep: bool, x: &[f32], weight: &[f32], inputs: usize) {
    let outputs = weight.len() / inputs;
    let shape = [x.len() / inputs, inputs, outputs];
    multiply(out, keep, 1.0, (x, 1, inputs), (weight, 1, outputs), shape);
}

/// out = keep * out + slopes * weight turned
fn back(out: &mut [f32], keep: bool, slopes: &[f32], weight: &[f32], inputs: usize) {
    let outputs = weight.len() / inputs;
    let shape = [slopes.len() / outputs, outputs, inputs];
    multiply(
        out,
        keep,
        1.0,
        (slopes, 1, outputs),
        (weight, outputs, 1),
        shape,
    );
}

/// weight -= SPEED * x turned * slopes
fn learn(weight: &mut [f32], x: &[f32], slopes: &[f32], inputs: usize) {
    let outputs = weight.len() / inputs;
    let shape = [inputs, x.len() / inputs, outputs];
    multiply(
        weight,
        true,
        -SPEED,
        (x, inputs, 1),
        (slopes, 1, outputs),
        shape,
    );
}

/// Copies one head of one text, whose rows are next to each other, into its place.
fn put(small: &[f32], size: usize, whole: &mut [f32], width: usize) {
    for (small, whole) in small.chunks_exact(size).zip(whole.chunks_mut(width)) {
        whole[..size].copy_from_slice(small);
    }
}

impl Transformer {
    fn new(width: usize, rng: &mut Rng) -> Transformer {
        let scale = 3.4 / (width as f64).sqrt();
        Transformer {
            width,
            letters: numbers(LETTERS * width, 2.0, rng),
            places: numbers(LENGTH * width, 1.0, rng),
            inward: std::array::from_fn(|_| numbers(width * width, scale, rng)),
            output: numbers(width * width, scale, rng),
            widen: numbers(width * 4 * width, scale, rng),
            bias: vec![0.0; 4 * width],
            narrow: numbers(4 * width * width, 0.5 * scale, rng),
            scores: numbers(width * LETTERS, scale, rng),
        }
    }

    fn train(&mut self, inputs: &[u8], targets: &[u8], room: &mut Room) -> f64 {
        let width = self.width;
        let size = width / HEADS;
        let scale = 1.0 / (size as f32).sqrt();
        let block = LENGTH * LENGTH;
        // The first number of each head of each text, in the order of the attention.
        let heads = inputs.len() / LENGTH * HEADS;
        let start = |number: usize| number / HEADS * LENGTH * width + number % HEADS * size;
        let mut small = vec![0.0; LENGTH * size];
        let Room {
            x,
            normals,
            factors,
            parts,
            attention,
            mixed,
            hidden,
            ..
        } = room;
        let [n1, n2, n3] = normals;
        for (row, x) in x.chunks_exact_mut(width).enumerate() {
            let letter = &self.letters[inputs[row] as usize * width..][..width];
            let place = &self.places[row % LENGTH * width..][..width];
            for ((x, letter), place) in x.iter_mut().zip(letter).zip(place) {
                *x = letter + place;
            }
        }
        normalise(x, width, n1, &mut factors[0]);
        for (part, weight) in parts.iter_mut().zip(&self.inward) {
            forward(part, false, n1, weight, width);
        }
        let [q, k, v] = parts;
        for (number, weights) in attention.chunks_exact_mut(block).enumerate().take(heads) {
            let at = start(number);
            let shape = [LENGTH, size, LENGTH];
            multiply(
                weights,
                false,
                scale,
                (&q[at..], 1, width),
                (&k[at..], width, 1),
                shape,
            );
            softmax_attention(weights);
            let shape = [LENGTH, LENGTH, size];
            multiply(
                &mut small,
                false,
                1.0,
                (weights, 1, LENGTH),
                (&v[at..], 1, width),
                shape,
            );
            put(&small, size, &mut mixed[at..], width);
        }
        forward(x, true, mixed, &self.output, width);
        normalise(x, width, n2, &mut factors[1]);
        forward(hidden, false, n2, &self.widen, width);
        relu(hidden, &self.bias);
        forward(x, true, hidden, &self.narrow, 4 * width);
        normalise(x, width, n3, &mut factors[2]);

        let Room {
            d_scores,
            d_x,
            d_normal,
            d_hidden,
            d_mixed,
            d_parts,
            ..
        } = room;
        forward(d_scores, false, n3, &self.scores, width);
        let loss = cross_entropy(d_scores, targets);
        back(d_normal, false, d_scores, &self.scores, width);
        learn(&mut self.scores, n3, d_scores, width);
        d_x.fill(0.0);
        normalise_back(d_normal, width, n3, &factors[2], d_x);
        back(d_hidden, false, d_x, &self.narrow, 4 * width);
        relu_back(d_hidden, hidden, &mut self.bias);
        learn(&mut self.narrow, hidden, d_x, 4 * width);
        back(d_normal, false, d_hidden, &self.widen, width);
        learn(&mut self.widen, n2, d_hidden, width);
        normalise_back(d_normal, width, n2, &factors[1], d_x);
        back(d_mixed, false, d_x, &self.output, width);
        learn(&mut self.output, mixed, d_x, width);
        let mut d_weights = vec![0.0; block];
        for (number, weights) in attention.chunks_exact(block).enumerate().take(heads) {
            let at = start(number);
            let slopes = (&d_mixed[at..], 1, width);
            let shape = [LENGTH, size, LENGTH];
            multiply(
                &mut d_weights,
                false,
                1.0,
                slopes,
                (&v[at..], width, 1),
                shape,
            );
            attention_back(&mut d_weights, weights, scale);
            let shape = [LENGTH, LENGTH, size];
            let d_weights = &d_weights[..];
            for (left, right, out) in [
                ((d_weights, 1, LENGTH), (&k[at..], 1, width), 0),
                ((d_weights, LENGTH, 1), (&q[at..], 1, width), 1),
                ((weights, LENGTH, 1), slopes, 2),
            ] {
                multiply(&mut small, false, 1.0, left, right, shape);
                put(&small, size, &mut d_parts[out][at..], width);
            }
        }
        for (i, (weight, slopes)) in self.inward.iter_mut().zip(d_parts).enumerate() {
            back(d_normal, i > 0, slopes, weight, width);
            learn(weight, n1, slopes, width);
        }
        normalise_back(d_normal, width, n1, &factors[0], d_x);
        for (row, slopes) in d_x.chunks_exact(width).enumerate() {
            let letter = inputs[row] as usize * width;
            add(&mut self.letters[letter..letter + width], -SPEED, slopes);
            let place = row % LENGTH * width;
            add(&mut self.places[place..place + width], -SPEED, slopes);
        }
        loss / inputs.len() as f64
    }

    fn size(&self) -> f64 {
        let [query, key, value] = &self.inward;
        let rest = [
            &self.letters,
            &self.places,
            &self.output,
            &self.widen,
            &self.bias,
        ];
        rest.into_iter()
            .chain([query, key, value, &self.narrow, &self.scores])
            .flatten()
            .map(|value| (value * value) as f64)
            .sum()
    }
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (width, batch, steps) = (args[0], args[1], args[2]);
    let mut rng = Rng { state: 21013 };
    let text = make_text(20000, &mut rng);
    let mut model = Transformer::new(width, &mut rng);
    let started = Instant::now();
    let mut room = Room::new(batch * LENGTH, width);
    let (mut inputs, mut targets) = (Vec::new(), Vec::new());
    let mut losses = Vec::new();
    for _ in 0..steps {
        inputs.clear();
        targets.clear();
        for _ in 0..batch {
            let start = rng.next() as usize % (20000 - LENGTH - 1);
            inputs.extend_from_slice(&text[start..start + LENGTH]);
            targets.extend_from_slice(&text[start + 1..start + LENGTH + 1]);
        }
        losses.push(model.train(&inputs, &targets, &mut room));
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    println!(
        "char_transformer width={width} batch={batch} steps={steps} first={:.4} last={:.3} mean={:.3} size={:.1}",
        losses[0],
        losses[steps - 1],
        losses.iter().sum::<f64>() / steps as f64,
        model.size()
    );
}

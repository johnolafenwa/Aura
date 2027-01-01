//! Trains a classifier. The network never changes, so the steps back are written out and
//! no tape is kept. The gemm crate multiplies into buffers that are used again.
use gemm::{gemm, Parallelism};
use multiversion::multiversion;
use std::time::Instant;

const INPUTS: usize = 64;
const CLASSES: usize = 10;
const BATCH: usize = 64;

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

/// One layer, with its numbers for one batch.
struct Layer {
    inputs: usize,
    outputs: usize,
    weights: Vec<f32>,
    bias: Vec<f32>,
    values: Vec<f32>,
    slopes: Vec<f32>,
}

impl Layer {
    fn forward(&mut self, x: &[f32], relu: bool) {
        let shape = [x.len() / self.inputs, self.inputs, self.outputs];
        self.values.resize(shape[0] * self.outputs, 0.0);
        let weights = (&self.weights[..], 1, self.outputs);
        multiply(
            &mut self.values,
            false,
            1.0,
            (x, 1, self.inputs),
            weights,
            shape,
        );
        finish(&mut self.values, &self.bias, relu);
    }

    /// Moves the weights down the slopes of the outputs. The slopes of the inputs are
    /// worked out first, if there is room for them.
    fn backward(&mut self, x: &[f32], relu: bool, before: Option<&mut [f32]>) {
        if relu {
            clear(&mut self.slopes, &self.values);
        }
        let (inputs, outputs) = (self.inputs, self.outputs);
        let slopes = (&self.slopes[..], 1, outputs);
        if let Some(before) = before {
            let turned = (&self.weights[..], outputs, 1);
            multiply(before, false, 1.0, slopes, turned, [BATCH, outputs, inputs]);
        }
        let shape = [inputs, BATCH, outputs];
        multiply(&mut self.weights, true, -0.1, (x, inputs, 1), slopes, shape);
        for row in self.slopes.chunks_exact(outputs) {
            for (bias, slope) in self.bias.iter_mut().zip(row) {
                *bias -= 0.1 * slope;
            }
        }
    }
}

#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn finish(values: &mut [f32], bias: &[f32], relu: bool) {
    let least = if relu { 0.0 } else { f32::MIN };
    for row in values.chunks_exact_mut(bias.len()) {
        for (value, bias) in row.iter_mut().zip(bias) {
            *value = (*value + bias).max(least);
        }
    }
}

/// Drops the slopes of the values that relu made zero.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn clear(slopes: &mut [f32], values: &[f32]) {
    for (slope, value) in slopes.iter_mut().zip(values) {
        *slope = if *value > 0.0 { *slope } else { 0.0 };
    }
}

/// The loss of the batch. Leaves the slopes of the scores in `slopes`.
fn cross_entropy(scores: &[f32], targets: &[u8], slopes: &mut [f32]) -> f64 {
    let mut total = 0.0;
    let rows = scores
        .as_chunks::<CLASSES>()
        .0
        .iter()
        .zip(slopes.as_chunks_mut::<CLASSES>().0);
    for ((scores, slopes), &target) in rows.zip(targets) {
        let largest = scores.iter().fold(f32::MIN, |a, &b| a.max(b));
        let mut sum = 0.0;
        for (slope, score) in slopes.iter_mut().zip(scores) {
            *slope = (score - largest).exp();
            sum += *slope;
        }
        total -= ((slopes[target as usize] / sum) as f64).ln();
        for slope in slopes.iter_mut() {
            *slope /= sum * BATCH as f32;
        }
        slopes[target as usize] -= 1.0 / BATCH as f32;
    }
    total / BATCH as f64
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (count, hidden, epochs) = (args[0] / BATCH * BATCH, args[1], args[2]);
    let mut rng = Rng { state: 18013 };
    let middles = numbers(CLASSES * INPUTS, 1.6, &mut rng);
    let mut x = numbers(count * INPUTS, 3.0, &mut rng);
    let mut labels = Vec::with_capacity(count);
    for row in x.as_chunks_mut::<INPUTS>().0 {
        let label = rng.next() as usize % CLASSES;
        labels.push(label as u8);
        for (value, middle) in row.iter_mut().zip(&middles[label * INPUTS..]) {
            *value += middle;
        }
    }
    let sizes = [(INPUTS, hidden), (hidden, hidden), (hidden, CLASSES)];
    let [mut a, mut b, mut c] = sizes.map(|(inputs, outputs)| Layer {
        inputs,
        outputs,
        weights: numbers(inputs * outputs, 3.4 / (inputs as f64).sqrt(), &mut rng),
        bias: vec![0.0; outputs],
        values: Vec::new(),
        slopes: vec![0.0; BATCH * outputs],
    });
    let started = Instant::now();
    let (mut first, mut last) = (0.0, 0.0);
    for epoch in 0..epochs {
        let mut total = 0.0;
        for (x, targets) in x
            .as_chunks::<{ BATCH * INPUTS }>()
            .0
            .iter()
            .zip(labels.as_chunks::<BATCH>().0)
        {
            a.forward(x, true);
            b.forward(&a.values, true);
            c.forward(&b.values, false);
            total += cross_entropy(&c.values, targets, &mut c.slopes);
            c.backward(&b.values, false, Some(&mut b.slopes));
            b.backward(&a.values, true, Some(&mut a.slopes));
            a.backward(x, true, None);
        }
        last = total / (count / BATCH) as f64;
        if epoch == 0 {
            first = last;
        }
    }
    let mut right = 0;
    for (x, targets) in x
        .as_chunks::<{ BATCH * INPUTS }>()
        .0
        .iter()
        .zip(labels.as_chunks::<BATCH>().0)
    {
        a.forward(x, true);
        b.forward(&a.values, true);
        c.forward(&b.values, false);
        for (scores, &target) in c.values.as_chunks::<CLASSES>().0.iter().zip(targets) {
            let best = (0..CLASSES)
                .rev()
                .max_by(|&i, &j| scores[i].total_cmp(&scores[j]));
            right += (best == Some(target as usize)) as usize;
        }
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let weights = [&a, &b, &c]
        .into_iter()
        .flat_map(|layer| layer.weights.iter().chain(&layer.bias));
    let size: f64 = weights.map(|weight| (weight * weight) as f64).sum();
    println!(
        "tape_autograd samples={count} hidden={hidden} epochs={epochs} first={first:.4} last={last:.4} right={right} size={size:.3}"
    );
}

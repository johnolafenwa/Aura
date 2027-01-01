//! Trains an LSTM to add up the two marked numbers of a sequence, by walking forwards and
//! then backwards through time.
//!
//! The inputs and the hidden values lie side by side in one matrix, so each moment takes
//! one product each way. All moments share buffers that are used again for every step.
use gemm::{gemm, Parallelism};
use multiversion::multiversion;
use std::time::Instant;

const INPUTS: usize = 2;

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

#[inline(always)]
fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + exp(-x))
}

#[inline(always)]
fn tanh(x: f32) -> f32 {
    1.0 - 2.0 / (1.0 + exp((2.0 * x).min(40.0)))
}

/// The parts of a row for each gate: input, forget, new content and output.
#[inline(always)]
fn gates(row: &[f32], size: usize) -> [&[f32]; 4] {
    [0, 1, 2, 3].map(|gate| &row[gate * size..][..size])
}

/// Turns the raw gates of a moment into gates, and works out the new cell and hidden
/// values. A joined row holds the inputs and then the hidden values.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn enter_moment(
    raw: &mut [f32],
    cell: &[f32],
    next_cell: &mut [f32],
    shown: &mut [f32],
    joined: &mut [f32],
    size: usize,
) {
    let rows = raw.chunks_exact_mut(4 * size).zip(cell.chunks_exact(size));
    let nexts = next_cell
        .chunks_exact_mut(size)
        .zip(shown.chunks_exact_mut(size))
        .zip(joined.chunks_exact_mut(INPUTS + size));
    for ((raw, cell), ((next_cell, shown), joined)) in rows.zip(nexts) {
        for (gate, values) in raw.chunks_exact_mut(size).enumerate() {
            if gate == 2 {
                values.iter_mut().for_each(|value| *value = tanh(*value));
            } else {
                values.iter_mut().for_each(|value| *value = sigmoid(*value));
            }
        }
        let [enter, keep, content, show] = gates(raw, size);
        for i in 0..size {
            next_cell[i] = keep[i] * cell[i] + enter[i] * content[i];
            shown[i] = tanh(next_cell[i]);
        }
        let hidden = &mut joined[INPUTS..][..size];
        for i in 0..size {
            hidden[i] = show[i] * shown[i];
        }
    }
}

/// Works out the slopes of the raw gates, and changes `d_cell` to the moment before.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn leave_moment(
    values: &[f32],
    cell: &[f32],
    shown: &[f32],
    d_hidden: &[f32],
    d_cell: &mut [f32],
    raw: &mut [f32],
    size: usize,
) {
    let befores = values
        .chunks_exact(4 * size)
        .zip(cell.chunks_exact(size))
        .zip(shown.chunks_exact(size));
    let slopes = d_hidden
        .chunks_exact(INPUTS + size)
        .zip(d_cell.chunks_exact_mut(size))
        .zip(raw.chunks_exact_mut(4 * size));
    for (((values, cell), shown), ((d_hidden, d_cell), raw)) in befores.zip(slopes) {
        let [enter, keep, content, show] = gates(values, size);
        let d_hidden = &d_hidden[INPUTS..][..size];
        let (a, rest) = raw.split_at_mut(size);
        let (b, rest) = rest.split_at_mut(size);
        let (c, d) = rest.split_at_mut(size);
        let d = &mut d[..size];
        for i in 0..size {
            let through = d_cell[i] + d_hidden[i] * show[i] * (1.0 - shown[i] * shown[i]);
            a[i] = through * content[i] * enter[i] * (1.0 - enter[i]);
            b[i] = through * cell[i] * keep[i] * (1.0 - keep[i]);
            c[i] = through * enter[i] * (1.0 - content[i] * content[i]);
            d[i] = d_hidden[i] * shown[i] * show[i] * (1.0 - show[i]);
            d_cell[i] = through * keep[i];
        }
    }
}

#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn add_rows(total: &mut [f32], rows: &[f32]) {
    for row in rows.chunks_exact(total.len()) {
        for (total, value) in total.iter_mut().zip(row) {
            *total += value;
        }
    }
}

#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn step_down(weights: &mut [f32], slopes: &[f32], step: f32) {
    for (weight, slope) in weights.iter_mut().zip(slopes) {
        *weight -= step * slope;
    }
}

#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn square_sum(values: &[f32]) -> f64 {
    let mut lanes = [0.0f64; 16];
    let (chunks, rest) = values.as_chunks::<16>();
    for chunk in chunks {
        for lane in 0..16 {
            lanes[lane] += (chunk[lane] * chunk[lane]) as f64;
        }
    }
    let rest: f64 = rest.iter().map(|value| (value * value) as f64).sum();
    lanes.iter().sum::<f64>() + rest
}

/// The learned numbers, or their slopes.
struct Weights {
    gates: Vec<f32>,
    bias: Vec<f32>,
    answer: Vec<f32>,
    answer_bias: f32,
}

/// The values of all moments. Moment t reads from place t and writes to place t + 1.
struct Buffers {
    joined: Vec<f32>,
    cells: Vec<f32>,
    gates: Vec<f32>,
    shown: Vec<f32>,
    raw: Vec<f32>,
    d_joined: Vec<f32>,
    d_cell: Vec<f32>,
}

struct Shape {
    size: usize,
    length: usize,
    rows: usize,
}

struct Batch {
    /// The number and the mark of each row, for each moment.
    inputs: Vec<[f32; INPUTS]>,
    answers: Vec<f32>,
}

impl Shape {
    fn joined(&self) -> usize {
        self.rows * (INPUTS + self.size)
    }

    /// Runs one batch and leaves its slopes. Returns the loss.
    fn learn(&self, batch: &Batch, model: &Weights, slopes: &mut Weights, b: &mut Buffers) -> f64 {
        let &Shape { size, length, rows } = self;
        let (wide, cells) = (INPUTS + size, rows * size);
        for t in 0..length {
            let (now, next) = b.joined.split_at_mut((t + 1) * self.joined());
            let now = &mut now[t * self.joined()..];
            for (row, input) in now.chunks_exact_mut(wide).zip(&batch.inputs[t * rows..]) {
                row[..INPUTS].copy_from_slice(input);
            }
            let raw = &mut b.gates[4 * t * cells..][..4 * cells];
            for row in raw.chunks_exact_mut(4 * size) {
                row.copy_from_slice(&model.bias);
            }
            let weights = (&model.gates[..], 1, 4 * size);
            multiply(
                raw,
                true,
                1.0,
                (now, 1, wide),
                weights,
                [rows, wide, 4 * size],
            );
            let (cell, next_cell) = b.cells.split_at_mut((t + 1) * cells);
            let shown = &mut b.shown[t * cells..][..cells];
            enter_moment(raw, &cell[t * cells..], next_cell, shown, next, size);
        }

        let last = &b.joined[length * self.joined()..];
        slopes.answer.fill(0.0);
        slopes.answer_bias = 0.0;
        let mut loss = 0.0;
        let outs = last
            .chunks_exact(wide)
            .zip(b.d_joined.chunks_exact_mut(wide));
        for ((hidden, d_joined), answer) in outs.zip(&batch.answers) {
            let hidden = &hidden[INPUTS..];
            let found: f32 = hidden.iter().zip(&model.answer).map(|(a, b)| a * b).sum();
            let error = found + model.answer_bias - answer;
            loss += (error * error) as f64;
            let slope = 2.0 * error / rows as f32;
            slopes.answer_bias += slope;
            step_down(&mut slopes.answer, hidden, -slope);
            for (value, weight) in d_joined[INPUTS..].iter_mut().zip(&model.answer) {
                *value = slope * weight;
            }
        }

        b.d_cell.fill(0.0);
        slopes.bias.fill(0.0);
        for t in (0..length).rev() {
            leave_moment(
                &b.gates[4 * t * cells..][..4 * cells],
                &b.cells[t * cells..][..cells],
                &b.shown[t * cells..][..cells],
                &b.d_joined,
                &mut b.d_cell,
                &mut b.raw,
                size,
            );
            let raw = (&b.raw[..], 1, 4 * size);
            let now = &b.joined[t * self.joined()..][..self.joined()];
            let shape = [wide, rows, 4 * size];
            multiply(
                &mut slopes.gates,
                t + 1 < length,
                1.0,
                (now, wide, 1),
                raw,
                shape,
            );
            add_rows(&mut slopes.bias, &b.raw);
            let turned = (&model.gates[..], 4 * size, 1);
            multiply(
                &mut b.d_joined,
                false,
                1.0,
                raw,
                turned,
                [rows, 4 * size, wide],
            );
        }
        loss / rows as f64
    }

    /// One number in each half of a sequence is marked.
    fn make_batch(&self, rng: &mut Rng) -> Batch {
        let &Shape { length, rows, .. } = self;
        let mut inputs = vec![[0.0; INPUTS]; length * rows];
        let mut answers = Vec::with_capacity(rows);
        for row in 0..rows {
            let first = rng.next() as usize % (length / 2);
            let second = length / 2 + rng.next() as usize % (length / 2);
            for place in 0..length {
                inputs[place * rows + row][0] = (rng.unit() - 0.5) as f32;
            }
            inputs[first * rows + row][1] = 1.0;
            inputs[second * rows + row][1] = 1.0;
            answers.push(inputs[first * rows + row][0] + inputs[second * rows + row][0]);
        }
        Batch { inputs, answers }
    }
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (size, length, rows, steps) = (args[0], args[1], args[2], args[3]);
    let mut rng = Rng { state: 22013 };
    let scale = 2.0 / (size as f64).sqrt();
    let mut gates = numbers(INPUTS * 4 * size, 1.0, &mut rng);
    gates.extend(numbers(size * 4 * size, scale, &mut rng));
    let mut model = Weights {
        gates,
        bias: vec![0.0; 4 * size],
        answer: numbers(size, scale, &mut rng),
        answer_bias: 0.0,
    };
    // A cell keeps most of its value at first.
    model.bias[size..2 * size].fill(1.0);
    let shape = Shape { size, length, rows };
    let batches: Vec<Batch> = (0..8).map(|_| shape.make_batch(&mut rng)).collect();
    let started = Instant::now();
    let mut slopes = Weights {
        gates: vec![0.0; model.gates.len()],
        bias: vec![0.0; 4 * size],
        answer: vec![0.0; size],
        answer_bias: 0.0,
    };
    let cells = rows * size;
    let mut buffers = Buffers {
        joined: vec![0.0; (length + 1) * shape.joined()],
        cells: vec![0.0; (length + 1) * cells],
        gates: vec![0.0; length * 4 * cells],
        shown: vec![0.0; length * cells],
        raw: vec![0.0; 4 * cells],
        d_joined: vec![0.0; shape.joined()],
        d_cell: vec![0.0; cells],
    };
    let mut losses = Vec::with_capacity(steps);
    for step in 0..steps {
        let batch = &batches[step % batches.len()];
        losses.push(shape.learn(batch, &model, &mut slopes, &mut buffers));
        let square = square_sum(&slopes.gates)
            + square_sum(&slopes.bias)
            + square_sum(&slopes.answer)
            + (slopes.answer_bias * slopes.answer_bias) as f64;
        let step = (0.3 * (1.0 / (square.sqrt() + 0.000001)).min(1.0)) as f32;
        step_down(&mut model.gates, &slopes.gates, step);
        step_down(&mut model.bias, &slopes.bias, step);
        step_down(&mut model.answer, &slopes.answer, step);
        model.answer_bias -= step * slopes.answer_bias;
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let weight = square_sum(&model.gates) + square_sum(&model.answer);
    println!(
        "lstm_train size={size} length={length} rows={rows} steps={steps} first={:.5} last={:.5} mean={:.5} weight={weight:.3}",
        losses[0],
        losses[steps - 1],
        losses.iter().sum::<f64>() / steps as f64
    );
}

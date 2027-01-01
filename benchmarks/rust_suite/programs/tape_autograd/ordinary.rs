//! Trains a classifier with an engine that writes every matrix operation on a tape, and
//! reads the tape backwards to find the slopes of the weights.
use ndarray::{s, Array2, ArrayView2, Axis, Zip};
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

/// Numbers between -scale / 2 and scale / 2.
fn random_matrix(rows: usize, columns: usize, scale: f64, rng: &mut Rng) -> Array2<f32> {
    Array2::from_shape_simple_fn((rows, columns), || ((rng.unit() - 0.5) * scale) as f32)
}

enum Step {
    Given,
    Product(usize, usize),
    AddRow(usize, usize),
    Relu(usize),
    /// Softmax cross-entropy against the tape's targets, with the chances kept aside.
    Loss(usize),
}

struct Entry {
    value: Array2<f32>,
    step: Step,
}

struct Tape<'a> {
    entries: Vec<Entry>,
    targets: &'a [usize],
    chances: Array2<f32>,
}

impl Tape<'_> {
    fn new(targets: &[usize]) -> Tape<'_> {
        Tape {
            entries: Vec::new(),
            targets,
            chances: Array2::zeros((1, 1)),
        }
    }

    fn push(&mut self, value: Array2<f32>, step: Step) -> usize {
        self.entries.push(Entry { value, step });
        self.entries.len() - 1
    }

    fn given(&mut self, value: ArrayView2<f32>) -> usize {
        self.push(value.to_owned(), Step::Given)
    }

    fn product(&mut self, left: usize, right: usize) -> usize {
        let value = self.entries[left].value.dot(&self.entries[right].value);
        self.push(value, Step::Product(left, right))
    }

    fn add_row(&mut self, input: usize, row: usize) -> usize {
        let value = &self.entries[input].value + &self.entries[row].value;
        self.push(value, Step::AddRow(input, row))
    }

    fn relu(&mut self, input: usize) -> usize {
        let value = self.entries[input].value.mapv(|value| value.max(0.0));
        self.push(value, Step::Relu(input))
    }

    fn loss(&mut self, input: usize) -> usize {
        self.chances = self.entries[input].value.clone();
        let mut total = 0.0;
        for (mut row, &target) in self.chances.rows_mut().into_iter().zip(self.targets) {
            let largest = row.fold(f32::NEG_INFINITY, |a, &b| a.max(b));
            row.mapv_inplace(|logit| (logit - largest).exp());
            let sum = row.sum();
            row /= sum;
            total -= (row[target] as f64).ln();
        }
        let loss = (total / self.targets.len() as f64) as f32;
        self.push(Array2::from_elem((1, 1), loss), Step::Loss(input))
    }

    /// The slope of the last entry with respect to every entry.
    fn backward(&self) -> Vec<Array2<f32>> {
        let mut slopes: Vec<Array2<f32>> = self
            .entries
            .iter()
            .map(|entry| Array2::zeros(entry.value.raw_dim()))
            .collect();
        slopes.last_mut().unwrap().fill(1.0);
        for (place, entry) in self.entries.iter().enumerate().rev() {
            let slope = std::mem::take(&mut slopes[place]);
            match entry.step {
                Step::Given => {}
                Step::Product(left, right) => {
                    slopes[left] += &slope.dot(&self.entries[right].value.t());
                    slopes[right] += &self.entries[left].value.t().dot(&slope);
                }
                Step::AddRow(input, row) => {
                    slopes[input] += &slope;
                    slopes[row] += &slope.sum_axis(Axis(0)).insert_axis(Axis(0));
                }
                Step::Relu(input) => {
                    Zip::from(&mut slopes[input])
                        .and(&slope)
                        .and(&self.entries[input].value)
                        .for_each(|total, &slope, &value| {
                            if value > 0.0 {
                                *total += slope;
                            }
                        });
                }
                Step::Loss(input) => {
                    let mut change = self.chances.clone();
                    for (row, &target) in self.targets.iter().enumerate() {
                        change[[row, target]] -= 1.0;
                    }
                    slopes[input] += &(change * (slope[[0, 0]] / self.targets.len() as f32));
                }
            }
            slopes[place] = slope;
        }
        slopes
    }
}

struct Network {
    /// Weights and biases take turns.
    weights: Vec<Array2<f32>>,
}

impl Network {
    /// Returns the place of the scores. The weights are the first entries.
    fn forward(&self, tape: &mut Tape, x: ArrayView2<f32>) -> usize {
        for weight in &self.weights {
            tape.given(weight.view());
        }
        let mut last = tape.given(x);
        for i in (0..self.weights.len()).step_by(2) {
            let product = tape.product(last, i);
            last = tape.add_row(product, i + 1);
            if i + 2 < self.weights.len() {
                last = tape.relu(last);
            }
        }
        last
    }
}

/// Every class has a middle, and samples lie around it.
fn make_samples(count: usize, rng: &mut Rng) -> (Array2<f32>, Vec<usize>) {
    let middles = random_matrix(CLASSES, INPUTS, 1.6, rng);
    let mut x = random_matrix(count, INPUTS, 3.0, rng);
    let mut labels = Vec::new();
    for mut row in x.rows_mut() {
        let label = rng.next() as usize % CLASSES;
        labels.push(label);
        row += &middles.row(label);
    }
    (x, labels)
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (count, hidden, epochs) = (args[0] / BATCH * BATCH, args[1], args[2]);
    let mut rng = Rng { state: 18013 };
    let (x, labels) = make_samples(count, &mut rng);
    let mut network = Network {
        weights: Vec::new(),
    };
    for pair in [INPUTS, hidden, hidden, CLASSES].windows(2) {
        let scale = 3.4 / (pair[0] as f64).sqrt();
        let weight = random_matrix(pair[0], pair[1], scale, &mut rng);
        network.weights.push(weight);
        network.weights.push(Array2::zeros((1, pair[1])));
    }
    let started = Instant::now();
    let (mut first, mut last) = (0.0, 0.0);
    for epoch in 0..epochs {
        let mut total = 0.0;
        for start in (0..count).step_by(BATCH) {
            let mut tape = Tape::new(&labels[start..start + BATCH]);
            let scores = network.forward(&mut tape, x.slice(s![start..start + BATCH, ..]));
            let loss = tape.loss(scores);
            total += tape.entries[loss].value[[0, 0]] as f64;
            let slopes = tape.backward();
            for (weight, slope) in network.weights.iter_mut().zip(&slopes) {
                weight.scaled_add(-0.1, slope);
            }
        }
        last = total / (count / BATCH) as f64;
        if epoch == 0 {
            first = last;
        }
    }
    // How many samples the trained network gets right.
    let mut tape = Tape::new(&[]);
    let scores = network.forward(&mut tape, x.view());
    let mut right = 0;
    for (row, &label) in tape.entries[scores].value.rows().into_iter().zip(&labels) {
        let mut best = 0;
        for column in 1..CLASSES {
            if row[column] > row[best] {
                best = column;
            }
        }
        if best == label {
            right += 1;
        }
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let size: f64 = network
        .weights
        .iter()
        .flatten()
        .map(|weight| (weight * weight) as f64)
        .sum();
    println!(
        "tape_autograd samples={count} hidden={hidden} epochs={epochs} first={first:.4} last={last:.4} right={right} size={size:.3}"
    );
}

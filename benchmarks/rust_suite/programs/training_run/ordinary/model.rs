//! The transformer: its parameters and their first values, the scores, the loss, and the gradients.

use std::f64::consts::PI;

use ndarray::{Array2, ArrayView2};

use crate::config::{Activation, Config};
use crate::loader::Batch;
use crate::random::Rng;
use crate::tape::{softmax, Tape, Var};

/// What a parameter starts as.
enum Start {
    Zeros,
    Ones,
    /// Normal numbers with this deviation.
    Normal(f64),
}

/// The name and the shape of a parameter.
#[derive(Debug, Clone)]
pub struct Parameter {
    pub name: String,
    pub shape: Vec<usize>,
}

impl Parameter {
    pub fn size(&self) -> usize {
        self.shape.iter().product()
    }
}

/// The parameters of a configuration, in their order.
pub fn parameters(config: &Config, vocabulary: usize) -> Vec<Parameter> {
    plan(config, vocabulary)
        .into_iter()
        .map(|(parameter, _)| parameter)
        .collect()
}

fn plan(config: &Config, vocabulary: usize) -> Vec<(Parameter, Start)> {
    let (width, hidden, scale) = (config.width, config.hidden, config.scale);
    let small = scale / (2.0 * config.layers as f64).sqrt();
    let mut plan = Vec::new();
    let mut add = |name: String, shape: &[usize], start| {
        plan.push((
            Parameter {
                name,
                shape: shape.to_vec(),
            },
            start,
        ));
    };
    add(
        "embed.tokens.weight".into(),
        &[vocabulary, width],
        Start::Normal(scale),
    );
    add(
        "embed.positions.weight".into(),
        &[config.context, width],
        Start::Normal(scale),
    );
    for i in 0..config.layers {
        for (norm, layer, [(inputs, middle), (inner, outputs)]) in [
            ("norm1", "attention", [(width, 3 * width), (width, width)]),
            ("norm2", "feed", [(width, hidden), (hidden, width)]),
        ] {
            add(format!("blocks.{i}.{norm}.weight"), &[width], Start::Ones);
            add(format!("blocks.{i}.{norm}.bias"), &[width], Start::Zeros);
            add(
                format!("blocks.{i}.{layer}.input.weight"),
                &[inputs, middle],
                Start::Normal(scale),
            );
            add(
                format!("blocks.{i}.{layer}.input.bias"),
                &[middle],
                Start::Zeros,
            );
            add(
                format!("blocks.{i}.{layer}.output.weight"),
                &[inner, outputs],
                Start::Normal(small),
            );
            add(
                format!("blocks.{i}.{layer}.output.bias"),
                &[outputs],
                Start::Zeros,
            );
        }
    }
    add("norm.weight".into(), &[width], Start::Ones);
    add("norm.bias".into(), &[width], Start::Zeros);
    if !config.tied {
        add(
            "head.weight".into(),
            &[vocabulary, width],
            Start::Normal(scale),
        );
    }
    plan
}

/// The numbers of a parameter as a matrix. A vector is one row.
pub fn matrix(parameter: &Parameter, values: Vec<f32>) -> Array2<f32> {
    let columns = *parameter.shape.last().expect("a parameter has a shape");
    Array2::from_shape_vec((values.len() / columns, columns), values).expect("the sizes agree")
}

pub struct Model {
    pub parameters: Vec<Parameter>,
    pub values: Vec<Array2<f32>>,
    /// The generator that drops numbers while the model trains.
    pub dropping: Rng,
    heads: usize,
    layers: usize,
    activation: Activation,
    tied: bool,
    dropout: f64,
}

/// A batch on a tape: the leaves of the parameters, and the scores.
struct Pass<'a> {
    tape: Tape<'a>,
    leaves: Vec<Var>,
    scores: Var,
}

/// Hands out the leaves of the parameters in their order.
struct Leaves<'b>(std::slice::Iter<'b, Var>);

impl Leaves<'_> {
    fn next(&mut self) -> Var {
        *self.0.next().expect("the model has this parameter")
    }

    fn norm(&mut self, tape: &mut Tape, x: Var) -> Var {
        let normal = tape.normalize(x);
        let scaled = tape.multiply_row(normal, self.next());
        tape.add_row(scaled, self.next())
    }

    fn linear(&mut self, tape: &mut Tape, x: Var) -> Var {
        let product = tape.matmul(x, self.next());
        tape.add_row(product, self.next())
    }
}

impl Model {
    pub fn new(config: &Config, vocabulary: usize) -> Model {
        let mut rng = Rng::stream(config.model_seed, 3, 0);
        let mut parameters = Vec::new();
        let mut values = Vec::new();
        for (parameter, start) in plan(config, vocabulary) {
            let size = parameter.size();
            let numbers = match start {
                Start::Zeros => vec![0.0; size],
                Start::Ones => vec![1.0; size],
                Start::Normal(scale) => (0..size)
                    .map(|_| (normal(&mut rng) * scale) as f32)
                    .collect(),
            };
            values.push(matrix(&parameter, numbers));
            parameters.push(parameter);
        }
        Model {
            parameters,
            values,
            dropping: Rng::stream(config.model_seed, 4, 0),
            heads: config.heads,
            layers: config.layers,
            activation: config.activation,
            tied: config.tied,
            dropout: config.dropout,
        }
    }

    /// How many numbers the model has.
    pub fn size(&self) -> usize {
        self.values.iter().map(Array2::len).sum()
    }

    fn drop<'a>(&self, tape: &mut Tape<'a>, x: Var, dropping: &mut Option<&mut Rng>) -> Var {
        let Some(rng) = dropping else { return x };
        let kept = (1.0 / (1.0 - self.dropout)) as f32;
        let shape = tape.value(x).raw_dim();
        let factors =
            Array2::from_shape_simple_fn(
                shape,
                || if rng.unit() < self.dropout { 0.0 } else { kept },
            );
        tape.mask(x, factors)
    }

    /// The scores of windows. With a generator, numbers are dropped.
    fn forward(&self, inputs: &[u16], windows: usize, mut dropping: Option<&mut Rng>) -> Pass<'_> {
        let mut dropping = dropping.take_if(|_| self.dropout > 0.0);
        let places = inputs.len() / windows;
        let mut tape = Tape::new();
        let leaves: Vec<Var> = self
            .values
            .iter()
            .map(|value| tape.leaf(value.view()))
            .collect();
        let mut next = Leaves(leaves.iter());
        let table = next.next();
        let tokens = tape.rows(
            table,
            inputs.iter().map(|&token| usize::from(token)).collect(),
        );
        let positions = tape.rows(next.next(), (0..inputs.len()).map(|i| i % places).collect());
        let x = tape.add(tokens, positions);
        let mut x = self.drop(&mut tape, x, &mut dropping);
        for _ in 0..self.layers {
            let normal = next.norm(&mut tape, x);
            let parts = next.linear(&mut tape, normal);
            let mixed = tape.attention(parts, self.heads, windows);
            let out = next.linear(&mut tape, mixed);
            let out = self.drop(&mut tape, out, &mut dropping);
            x = tape.add(x, out);
            let normal = next.norm(&mut tape, x);
            let inner = next.linear(&mut tape, normal);
            let active = tape.activate(inner, self.activation);
            let out = next.linear(&mut tape, active);
            let out = self.drop(&mut tape, out, &mut dropping);
            x = tape.add(x, out);
        }
        let last = next.norm(&mut tape, x);
        let head = if self.tied { table } else { next.next() };
        let scores = tape.matmul_transposed(last, head);
        Pass {
            tape,
            leaves,
            scores,
        }
    }

    /// The mean loss of a batch and the gradients of the parameters.
    pub fn gradients(&mut self, batch: &Batch, is_training: bool) -> (f64, Vec<Array2<f32>>) {
        let mut rng = self.dropping.clone();
        let pass = self.forward(
            &batch.inputs,
            batch.windows,
            is_training.then_some(&mut rng),
        );
        let scores = pass.tape.value(pass.scores);
        let count = batch.targets.len();
        let loss = losses(&scores, &batch.targets).sum::<f64>() / count as f64;
        let mut slope = scores.to_owned();
        for (mut row, &target) in slope.rows_mut().into_iter().zip(&batch.targets) {
            softmax(row.as_slice_mut().expect("rows lie together"));
            row[usize::from(target)] -= 1.0;
            row /= count as f32;
        }
        let mut gradients = pass.tape.backward(pass.scores, slope);
        let found = pass
            .leaves
            .iter()
            .map(|&leaf| gradients.take(leaf).expect("all parameters are used"));
        let found = found.collect();
        self.dropping = rng;
        (loss, found)
    }

    /// The sum of the losses of a batch, and how many targets have the highest score.
    pub fn evaluate(&self, batch: &Batch) -> (f64, usize) {
        let pass = self.forward(&batch.inputs, batch.windows, None);
        let scores = pass.tape.value(pass.scores);
        let rows = scores.rows().into_iter().zip(&batch.targets);
        let right = rows
            .filter(|(row, &target)| highest(row.iter().copied()) == usize::from(target))
            .count();
        (losses(&scores, &batch.targets).sum(), right)
    }

    /// The scores after the last token of one window.
    pub fn next_scores(&self, tokens: &[u16]) -> Vec<f32> {
        let pass = self.forward(tokens, 1, None);
        pass.tape.value(pass.scores).row(tokens.len() - 1).to_vec()
    }
}

/// The place of the highest number, the first of equal ones.
pub fn highest(numbers: impl Iterator<Item = f32>) -> usize {
    let mut best = (0, f32::NEG_INFINITY);
    for (i, number) in numbers.enumerate() {
        if number > best.1 {
            best = (i, number);
        }
    }
    best.0
}

fn normal(rng: &mut Rng) -> f64 {
    let a = rng.unit();
    let b = rng.unit();
    (-2.0 * a.ln()).sqrt() * (2.0 * PI * b).cos()
}

/// The loss of each token.
fn losses<'b>(scores: &'b ArrayView2<f32>, targets: &'b [u16]) -> impl Iterator<Item = f64> + 'b {
    scores
        .rows()
        .into_iter()
        .zip(targets)
        .map(|(row, &target)| {
            let highest = row.fold(f32::NEG_INFINITY, |a, &b| a.max(b));
            let sum: f64 = row
                .iter()
                .map(|&score| f64::from(score - highest).exp())
                .sum();
            sum.ln() - f64::from(row[usize::from(target)] - highest)
        })
}

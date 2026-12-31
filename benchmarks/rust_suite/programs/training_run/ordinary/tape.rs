//! Automatic differentiation: operations on matrices write themselves on a tape, and the
//! gradients come from going back over it.

use std::f64::consts::FRAC_2_PI;

use ndarray::{linalg::general_mat_mul, s, Array1, Array2, ArrayView2, Axis, CowArray, Ix2, Zip};

use crate::config::Activation;

/// The place of a value on its tape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Var(usize);

enum Operation {
    /// A value from outside.
    Leaf,
    /// Rows of a table.
    Rows(Var, Vec<usize>),
    Add(Var, Var),
    /// One row added to every row.
    AddRow(Var, Var),
    /// Every row times one row, number by number.
    MultiplyRow(Var, Var),
    /// Numbers times constants.
    Mask(Var, Array2<f32>),
    MatMul(Var, Var),
    /// A matrix times the transpose of another.
    MatMulTransposed(Var, Var),
    /// Rows with mean 0 and variance 1, and the roots they were divided by.
    Normalize(Var, Array1<f32>),
    /// The slope of the activation at each number.
    Activate(Var, Array2<f32>),
    Attention(Var, Attention),
}

/// Causal self-attention over windows that lie below each other. The columns are the queries,
/// the keys and the values, each for all heads.
struct Attention {
    heads: usize,
    windows: usize,
    /// The shares of each window and head.
    shares: Vec<Array2<f32>>,
}

struct Node<'a> {
    value: CowArray<'a, f32, Ix2>,
    operation: Operation,
}

#[derive(Default)]
pub struct Tape<'a> {
    nodes: Vec<Node<'a>>,
}

/// The gradients of all values of a tape.
pub struct Gradients(Vec<Option<Array2<f32>>>);

impl Gradients {
    pub fn take(&mut self, var: Var) -> Option<Array2<f32>> {
        self.0[var.0].take()
    }

    fn add(&mut self, var: Var, change: Array2<f32>) {
        match &mut self.0[var.0] {
            Some(gradient) => *gradient += &change,
            empty => *empty = Some(change),
        }
    }
}

impl<'a> Tape<'a> {
    pub fn new() -> Self {
        Tape::default()
    }

    pub fn value(&self, var: Var) -> ArrayView2<'_, f32> {
        self.nodes[var.0].value.view()
    }

    fn push(&mut self, value: Array2<f32>, operation: Operation) -> Var {
        self.nodes.push(Node {
            value: value.into(),
            operation,
        });
        Var(self.nodes.len() - 1)
    }

    pub fn leaf(&mut self, value: ArrayView2<'a, f32>) -> Var {
        self.nodes.push(Node {
            value: value.into(),
            operation: Operation::Leaf,
        });
        Var(self.nodes.len() - 1)
    }

    pub fn rows(&mut self, table: Var, places: Vec<usize>) -> Var {
        let value = self.value(table).select(Axis(0), &places);
        self.push(value, Operation::Rows(table, places))
    }

    pub fn add(&mut self, a: Var, b: Var) -> Var {
        let value = &self.value(a) + &self.value(b);
        self.push(value, Operation::Add(a, b))
    }

    pub fn add_row(&mut self, x: Var, row: Var) -> Var {
        let value = &self.value(x) + &self.value(row);
        self.push(value, Operation::AddRow(x, row))
    }

    pub fn multiply_row(&mut self, x: Var, row: Var) -> Var {
        let value = &self.value(x) * &self.value(row);
        self.push(value, Operation::MultiplyRow(x, row))
    }

    pub fn mask(&mut self, x: Var, factors: Array2<f32>) -> Var {
        let value = &self.value(x) * &factors;
        self.push(value, Operation::Mask(x, factors))
    }

    pub fn matmul(&mut self, a: Var, b: Var) -> Var {
        let value = product(self.value(a), self.value(b));
        self.push(value, Operation::MatMul(a, b))
    }

    pub fn matmul_transposed(&mut self, a: Var, b: Var) -> Var {
        let value = product(self.value(a), self.value(b).t());
        self.push(value, Operation::MatMulTransposed(a, b))
    }

    pub fn normalize(&mut self, x: Var) -> Var {
        let mut value = self.value(x).to_owned();
        let mut roots = Array1::zeros(value.nrows());
        let count = value.ncols() as f32;
        for (mut row, root) in value.rows_mut().into_iter().zip(&mut roots) {
            let mean = row.sum() / count;
            row -= mean;
            *root = (row.dot(&row) / count + 0.00001).sqrt();
            row /= *root;
        }
        self.push(value, Operation::Normalize(x, roots))
    }

    pub fn activate(&mut self, x: Var, kind: Activation) -> Var {
        let function = match kind {
            Activation::Relu => relu,
            Activation::Gelu => gelu,
            Activation::Silu => silu,
        };
        let mut value = self.value(x).to_owned();
        let mut slopes = Array2::zeros(value.raw_dim());
        Zip::from(&mut value).and(&mut slopes).for_each(|x, slope| {
            let (y, steep) = function(f64::from(*x));
            (*x, *slope) = (y as f32, steep as f32);
        });
        self.push(value, Operation::Activate(x, slopes))
    }

    pub fn attention(&mut self, x: Var, heads: usize, windows: usize) -> Var {
        let x_value = self.value(x);
        let (rows, width) = (x_value.nrows(), x_value.ncols() / 3);
        let (places, size) = (rows / windows, width / heads);
        let scale = 1.0 / (size as f32).sqrt();
        let mut value = Array2::zeros((rows, width));
        let mut shares = Vec::with_capacity(windows * heads);
        for window in 0..windows {
            let lines = window * places..(window + 1) * places;
            for head in 0..heads {
                let [queries, keys, values] = parts(&x_value, lines.clone(), head, width, size);
                let mut share = Array2::zeros((places, places));
                general_mat_mul(scale, &queries, &keys.t(), 0.0, &mut share);
                for (place, mut row) in share.rows_mut().into_iter().enumerate() {
                    row.slice_mut(s![place + 1..]).fill(0.0);
                    softmax(
                        row.slice_mut(s![..=place])
                            .into_slice()
                            .expect("rows lie together"),
                    );
                }
                let mut out = value.slice_mut(s![lines.clone(), head * size..(head + 1) * size]);
                general_mat_mul(1.0, &share, &values, 0.0, &mut out);
                shares.push(share);
            }
        }
        self.push(
            value,
            Operation::Attention(
                x,
                Attention {
                    heads,
                    windows,
                    shares,
                },
            ),
        )
    }

    /// The gradients of all values, from the gradient of one that comes from them.
    pub fn backward(&self, from: Var, slope: Array2<f32>) -> Gradients {
        let mut gradients = Gradients(self.nodes.iter().map(|_| None).collect());
        gradients.add(from, slope);
        for (place, node) in self.nodes.iter().enumerate().take(from.0 + 1).rev() {
            if matches!(node.operation, Operation::Leaf) {
                continue;
            }
            if let Some(slope) = gradients.take(Var(place)) {
                self.go_back(node, slope, &mut gradients);
            }
        }
        gradients
    }

    fn go_back(&self, node: &Node, mut slope: Array2<f32>, gradients: &mut Gradients) {
        match &node.operation {
            Operation::Leaf => {}
            Operation::Rows(table, places) => {
                let mut change = Array2::zeros(self.value(*table).raw_dim());
                for (row, &place) in slope.rows().into_iter().zip(places) {
                    let mut target = change.row_mut(place);
                    target += &row;
                }
                gradients.add(*table, change);
            }
            Operation::Add(a, b) => {
                gradients.add(*a, slope.clone());
                gradients.add(*b, slope);
            }
            Operation::AddRow(x, row) => {
                gradients.add(*row, slope.sum_axis(Axis(0)).insert_axis(Axis(0)));
                gradients.add(*x, slope);
            }
            Operation::MultiplyRow(x, row) => {
                let change = (&slope * &self.value(*x)).sum_axis(Axis(0));
                gradients.add(*row, change.insert_axis(Axis(0)));
                slope *= &self.value(*row);
                gradients.add(*x, slope);
            }
            Operation::Mask(x, factors) | Operation::Activate(x, factors) => {
                slope *= factors;
                gradients.add(*x, slope);
            }
            Operation::MatMul(a, b) => {
                gradients.add(*b, product(self.value(*a).t(), slope.view()));
                gradients.add(*a, product(slope.view(), self.value(*b).t()));
            }
            Operation::MatMulTransposed(a, b) => {
                gradients.add(*b, product(slope.t(), self.value(*a)));
                gradients.add(*a, product(slope.view(), self.value(*b)));
            }
            Operation::Normalize(x, roots) => {
                let count = slope.ncols() as f32;
                for ((mut row, normal), root) in slope
                    .rows_mut()
                    .into_iter()
                    .zip(node.value.rows())
                    .zip(roots)
                {
                    let mean = row.sum() / count;
                    let along = row.dot(&normal) / count;
                    row.zip_mut_with(&normal, |slope, normal| {
                        *slope = (*slope - mean - normal * along) / root
                    });
                }
                gradients.add(*x, slope);
            }
            Operation::Attention(x, attention) => {
                let change = attention.go_back(&self.value(*x), &slope);
                gradients.add(*x, change);
            }
        }
    }
}

/// The product of two matrices, with its rows one after the other in memory.
fn product(a: ArrayView2<f32>, b: ArrayView2<f32>) -> Array2<f32> {
    let mut out = Array2::zeros((a.nrows(), b.ncols()));
    general_mat_mul(1.0, &a, &b, 0.0, &mut out);
    out
}

/// The queries, keys and values of one window and head.
fn parts<'b>(
    x: &'b ArrayView2<f32>,
    lines: std::ops::Range<usize>,
    head: usize,
    width: usize,
    size: usize,
) -> [ArrayView2<'b, f32>; 3] {
    std::array::from_fn(|part| {
        let start = part * width + head * size;
        x.slice(s![lines.clone(), start..start + size])
    })
}

impl Attention {
    fn go_back(&self, x: &ArrayView2<f32>, slope: &Array2<f32>) -> Array2<f32> {
        let width = slope.ncols();
        let (places, size) = (slope.nrows() / self.windows, width / self.heads);
        let scale = 1.0 / (size as f32).sqrt();
        let mut change = Array2::zeros(x.raw_dim());
        for (i, shares) in self.shares.iter().enumerate() {
            let (window, head) = (i / self.heads, i % self.heads);
            let lines = window * places..(window + 1) * places;
            let [queries, keys, values] = parts(x, lines.clone(), head, width, size);
            let columns =
                |part: usize| part * width + head * size..part * width + (head + 1) * size;
            let slope = slope.slice(s![lines.clone(), columns(0)]);
            let mut fits = product(slope, values.t());
            for (mut row, shares) in fits.rows_mut().into_iter().zip(shares.rows()) {
                let mean = row.dot(&shares);
                Zip::from(&mut row)
                    .and(&shares)
                    .for_each(|fit, share| *fit = share * (*fit - mean) * scale);
            }
            let mut put = |part, a: ArrayView2<f32>, b: ArrayView2<f32>| {
                general_mat_mul(
                    1.0,
                    &a,
                    &b,
                    0.0,
                    &mut change.slice_mut(s![lines.clone(), columns(part)]),
                );
            };
            put(0, fits.view(), keys);
            put(1, fits.t(), queries);
            put(2, shares.t(), slope);
        }
        change
    }
}

/// Numbers to shares that add up to 1.
pub fn softmax(row: &mut [f32]) {
    let highest = row.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut sum = 0.0;
    for x in row.iter_mut() {
        *x = (*x - highest).exp();
        sum += *x;
    }
    for x in row {
        *x /= sum;
    }
}

// The activations, each with its slope. A float64 keeps the cube of any float32.

fn relu(x: f64) -> (f64, f64) {
    if x > 0.0 {
        (x, 1.0)
    } else {
        (0.0, 0.0)
    }
}

fn gelu(x: f64) -> (f64, f64) {
    let root = FRAC_2_PI.sqrt();
    let t = (root * (x + 0.044715 * x * x * x)).tanh();
    let steep = (1.0 - t * t) * root * (1.0 + 0.134145 * x * x);
    (x / 2.0 * (1.0 + t), (1.0 + t) / 2.0 + x / 2.0 * steep)
}

fn silu(x: f64) -> (f64, f64) {
    let s = 1.0 / (1.0 + (-x).exp());
    (x * s, s + x * s * (1.0 - s))
}

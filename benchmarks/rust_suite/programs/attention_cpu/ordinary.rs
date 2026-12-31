//! Runs layers of multi-head attention over a batch of token vectors. Each token looks
//! only at itself and the tokens before it.
use ndarray::{s, Array2, Array3, ArrayView2, Axis};
use std::time::Instant;

const HEADS: usize = 8;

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

struct Attention {
    query: Array2<f32>,
    key: Array2<f32>,
    value: Array2<f32>,
    output: Array2<f32>,
}

impl Attention {
    /// The change of one text, [token, width].
    fn forward(&self, x: ArrayView2<f32>, allowed: &Array2<bool>) -> Array2<f32> {
        let size = x.ncols() / HEADS;
        let q = x.dot(&self.query);
        let k = x.dot(&self.key);
        let v = x.dot(&self.value);
        let scale = 1.0 / (size as f32).sqrt();
        let mut joined = Array2::zeros(x.raw_dim());
        for head in 0..HEADS {
            let part = s![.., head * size..(head + 1) * size];
            let mut scores = q.slice(part).dot(&k.slice(part).t()) * scale;
            scores.zip_mut_with(allowed, |score, &allowed| {
                if !allowed {
                    *score = f32::NEG_INFINITY;
                }
            });
            softmax(&mut scores);
            joined.slice_mut(part).assign(&scores.dot(&v.slice(part)));
        }
        joined.dot(&self.output)
    }
}

/// Softmax over each row.
fn softmax(scores: &mut Array2<f32>) {
    for mut row in scores.rows_mut() {
        let largest = row.fold(f32::NEG_INFINITY, |a, &b| a.max(b));
        row.mapv_inplace(|score| (score - largest).exp());
        let total = row.sum();
        row /= total;
    }
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (batch, length, width, layers) = (args[0], args[1], args[2], args[3]);
    let mut rng = Rng { state: 5519 };
    let scale = 3.0 / (width as f64).sqrt();
    let blocks: Vec<Attention> = (0..layers)
        .map(|_| Attention {
            query: random_matrix(width, width, scale, &mut rng),
            key: random_matrix(width, width, scale, &mut rng),
            value: random_matrix(width, width, scale, &mut rng),
            output: random_matrix(width, width, scale, &mut rng),
        })
        .collect();
    let mut x: Array3<f32> =
        Array3::from_shape_simple_fn((batch, length, width), || ((rng.unit() - 0.5) * 4.0) as f32);
    let started = Instant::now();
    // true where the column is not after the row.
    let allowed = Array2::from_shape_fn((length, length), |(row, column)| column <= row);
    for block in &blocks {
        for mut text in x.axis_iter_mut(Axis(0)) {
            let change = block.forward(text.view(), &allowed);
            text += &change;
        }
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let mean_square = |values: ndarray::ArrayViewD<f32>| {
        let total: f64 = values.iter().map(|value| (value * value) as f64).sum();
        total / values.len() as f64
    };
    println!(
        "attention_cpu tokens={} width={width} layers={layers} size={:.4} last={:.4} peak={:.3}",
        batch * length,
        mean_square(x.view().into_dyn()),
        mean_square(x.slice(s![.., -1, ..]).into_dyn()),
        x.iter().fold(0.0f32, |peak, value| peak.max(value.abs()))
    );
}

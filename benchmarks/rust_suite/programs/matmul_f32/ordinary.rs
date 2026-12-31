//! Runs numbers through a stack of wide feed-forward layers, which is mostly dense
//! float32 matrix products.
use ndarray::Array2;
use std::time::Instant;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// A matrix of numbers between -scale / 2 and scale / 2.
fn random_matrix(rows: usize, columns: usize, scale: f64, rng: &mut Rng) -> Array2<f32> {
    Array2::from_shape_simple_fn((rows, columns), || {
        ((rng.next() as f64 / 2147483647.0 - 0.5) * scale) as f32
    })
}

struct Layer {
    widen: Array2<f32>,
    narrow: Array2<f32>,
    bias: Array2<f32>,
}

impl Layer {
    fn new(width: usize, rng: &mut Rng) -> Layer {
        let scale = 2.0 / (width as f64).sqrt();
        Layer {
            widen: random_matrix(width, 4 * width, scale, rng),
            narrow: random_matrix(4 * width, width, scale, rng),
            bias: random_matrix(1, 4 * width, 0.1, rng),
        }
    }

    /// Widens each row four times, drops the negative numbers, narrows it again and
    /// adds the result to the input.
    fn forward(&self, x: &Array2<f32>) -> Array2<f32> {
        let hidden = (x.dot(&self.widen) + &self.bias).mapv(|value| value.max(0.0));
        x + hidden.dot(&self.narrow)
    }
}

/// How alike the rows are: every row times every other row.
fn similarity(x: &Array2<f32>) -> Array2<f32> {
    x.dot(&x.t()) / x.ncols() as f32
}

fn main() {
    let width: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let depth: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 307 };
    let layers: Vec<Layer> = (0..depth).map(|_| Layer::new(width, &mut rng)).collect();
    let mut x = random_matrix(width, width, 2.0, &mut rng);
    let started = Instant::now();
    for layer in &layers {
        x = layer.forward(&x);
    }
    let alike = similarity(&x);
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let trace: f64 = alike.diag().iter().map(|&value| value as f64).sum();
    let total: f64 = alike.iter().map(|value| value.abs() as f64).sum();
    let peak = x.iter().fold(0.0f32, |peak, value| peak.max(value.abs()));
    println!(
        "matmul_f32 width={width} depth={depth} energy={:.4} alike={:.4} peak={peak:.3}",
        trace / width as f64,
        total / alike.len() as f64
    );
}

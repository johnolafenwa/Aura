//! Fits many small Gaussian processes: it makes a covariance matrix for each group of
//! samples, factors it with Cholesky, and solves for the weights of the targets.
use ndarray::{Array2, Array3, ArrayView2, Axis};
use std::time::Instant;

const TARGETS: usize = 3;
const NOISE: f64 = 0.05;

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

/// Numbers between -1 and 1.
fn random_array(shape: [usize; 3], rng: &mut Rng) -> Array3<f64> {
    Array3::from_shape_simple_fn(shape, || rng.unit() * 2.0 - 1.0)
}

/// The samples times the samples turned, with noise on the diagonal.
fn covariance(samples: ArrayView2<f64>) -> Array2<f64> {
    let mut result = samples.dot(&samples.t()) / samples.ncols() as f64;
    result.diag_mut().mapv_inplace(|value| value + NOISE);
    result
}

/// The lower triangle whose product with itself turned gives the matrix.
fn factor(matrix: &Array2<f64>) -> Array2<f64> {
    let size = matrix.nrows();
    let mut lower = Array2::zeros((size, size));
    for i in 0..size {
        for j in 0..=i {
            let mut total = matrix[[i, j]];
            for k in 0..j {
                total -= lower[[i, k]] * lower[[j, k]];
            }
            lower[[i, j]] = if i == j {
                total.sqrt()
            } else {
                total / lower[[j, j]]
            };
        }
    }
    lower
}

/// Solves forwards with the triangle, then backwards with the triangle turned.
fn solve(lower: &Array2<f64>, targets: ArrayView2<f64>) -> Array2<f64> {
    let size = lower.nrows();
    let mut x = Array2::zeros(targets.raw_dim());
    for target in 0..targets.ncols() {
        for i in 0..size {
            let mut total = targets[[i, target]];
            for k in 0..i {
                total -= lower[[i, k]] * x[[k, target]];
            }
            x[[i, target]] = total / lower[[i, i]];
        }
        for i in (0..size).rev() {
            let mut total = x[[i, target]];
            for k in i + 1..size {
                total -= lower[[k, i]] * x[[k, target]];
            }
            x[[i, target]] = total / lower[[i, i]];
        }
    }
    x
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (systems, size) = (args[0], args[1]);
    let mut rng = Rng { state: 14057 };
    let samples = random_array([systems, size, size + 4], &mut rng);
    let targets = random_array([systems, size, TARGETS], &mut rng);
    let started = Instant::now();
    // The log of the determinants, and how well the targets fit.
    let (mut log_sizes, mut fit) = (0.0, 0.0);
    let (mut largest, mut error) = (0.0f64, 0.0f64);
    for (samples, targets) in samples.axis_iter(Axis(0)).zip(targets.axis_iter(Axis(0))) {
        let matrix = covariance(samples);
        let lower = factor(&matrix);
        let weights = solve(&lower, targets);
        log_sizes += lower
            .diag()
            .iter()
            .map(|value| 2.0 * value.ln())
            .sum::<f64>();
        fit += (&weights * &targets).sum();
        largest = weights.iter().fold(largest, |a, b| a.max(b.abs()));
        let missed = matrix.dot(&weights) - targets;
        error = missed.iter().fold(error, |a, b| a.max(b.abs()));
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    println!(
        "cholesky_solve systems={systems} size={size} log_size={:.6} fit={:.5} weight={largest:.5} exact={}",
        log_sizes / systems as f64,
        fit / systems as f64,
        error < 0.00000001
    );
}

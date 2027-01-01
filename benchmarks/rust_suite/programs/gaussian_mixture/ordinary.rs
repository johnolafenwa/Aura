//! Describes a cloud of points as a mix of a few normal distributions, each with its own
//! middle, width and tilt. Finds them by expectation-maximisation.
use ndarray::{Array1, Array2, Axis};
use std::f64::consts::PI;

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
fn random_matrix(rows: usize, columns: usize, scale: f64, rng: &mut Rng) -> Array2<f64> {
    Array2::from_shape_simple_fn((rows, columns), || (rng.unit() - 0.5) * scale)
}

/// Each group has a middle, and a matrix that stretches and turns its points.
fn make_points(count: usize, size: usize, groups: usize, rng: &mut Rng) -> Array2<f64> {
    let middles = random_matrix(groups, size, 12.0, rng);
    let stretches: Vec<Array2<f64>> = (0..groups)
        .map(|_| random_matrix(size, size, 4.0, rng))
        .collect();
    let mut points = random_matrix(count, size, 2.0, rng);
    for mut point in points.outer_iter_mut() {
        let limit = 1 + rng.next() as usize % groups;
        let group = rng.next() as usize % limit;
        let moved = point.dot(&stretches[group]) + middles.row(group);
        point.assign(&moved);
    }
    points
}

/// The lower triangle L with L times its transpose equal to `a`.
fn cholesky(a: &Array2<f64>) -> Array2<f64> {
    let size = a.nrows();
    let mut lower = Array2::zeros((size, size));
    for i in 0..size {
        for j in 0..=i {
            let mut total = a[[i, j]];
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

/// The inverse of a lower triangle.
fn invert(lower: &Array2<f64>) -> Array2<f64> {
    let size = lower.nrows();
    let mut inverse = Array2::zeros((size, size));
    for column in 0..size {
        inverse[[column, column]] = 1.0 / lower[[column, column]];
        for i in column + 1..size {
            let mut total = 0.0;
            for k in column..i {
                total -= lower[[i, k]] * inverse[[k, column]];
            }
            inverse[[i, column]] = total / lower[[i, i]];
        }
    }
    inverse
}

struct Normal {
    share: f64,
    middle: Array1<f64>,
    /// How the numbers of a point vary together.
    spread: Array2<f64>,
}

impl Normal {
    /// The logarithm of the share times the density at every point.
    fn log_density(&self, points: &Array2<f64>) -> Array1<f64> {
        let lower = cholesky(&self.spread);
        let log_size: f64 = lower.diag().iter().map(|value| value.ln()).sum();
        let steps = (points - &self.middle).dot(&invert(&lower).t());
        let top = self.share.ln() - log_size - 0.5 * self.middle.len() as f64 * (2.0 * PI).ln();
        steps.map_axis(Axis(1), |step| step.dot(&step) * -0.5 + top)
    }
}

/// How much every point belongs to every normal, and how well the mix fits on average.
fn expect(points: &Array2<f64>, mix: &[Normal]) -> (Array2<f64>, f64) {
    let mut parts = Array2::zeros((points.nrows(), mix.len()));
    for (mut column, normal) in parts.columns_mut().into_iter().zip(mix) {
        column.assign(&normal.log_density(points));
    }
    let mut fit = 0.0;
    for mut row in parts.outer_iter_mut() {
        let peak = row.fold(f64::MIN, |peak, &log| peak.max(log));
        row.mapv_inplace(|log| (log - peak).exp());
        let total = row.sum();
        row /= total;
        fit += total.ln() + peak;
    }
    (parts, fit / points.nrows() as f64)
}

/// Fits every normal to the points again, each point counted by how much it belongs to it.
fn maximise(points: &Array2<f64>, parts: &Array2<f64>) -> Vec<Normal> {
    let mut mix = Vec::with_capacity(parts.ncols());
    for weights in parts.columns() {
        let weight = weights.sum();
        let middle = points.t().dot(&weights) / weight;
        let gaps = points - &middle;
        let weighted = &gaps * &weights.insert_axis(Axis(1));
        let mut spread = weighted.t().dot(&gaps) / weight;
        // Keeps a normal from shrinking to a single point.
        spread.diag_mut().mapv_inplace(|value| value + 0.000001);
        mix.push(Normal {
            share: weight / points.nrows() as f64,
            middle,
            spread,
        });
    }
    mix
}

/// Normals of the same round shape, each around one of the points.
fn start(points: &Array2<f64>, groups: usize, rng: &mut Rng) -> Vec<Normal> {
    (0..groups)
        .map(|_| Normal {
            share: 1.0 / groups as f64,
            middle: points.row(rng.next() as usize % points.nrows()).to_owned(),
            spread: Array2::from_diag_elem(points.ncols(), 9.0),
        })
        .collect()
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (count, size, groups, rounds) = (args[0], args[1], args[2], args[3]);
    let mut rng = Rng { state: 28019 };
    let points = make_points(count, size, groups, &mut rng);
    let mut mix = start(&points, groups, &mut rng);
    let mut fits = Vec::with_capacity(rounds + 1);
    for _ in 0..rounds {
        let (parts, fit) = expect(&points, &mix);
        fits.push(fit);
        mix = maximise(&points, &parts);
    }
    fits.push(expect(&points, &mix).1);
    let shares = || mix.iter().map(|normal| normal.share);
    let widths = mix
        .iter()
        .map(|normal| normal.share * normal.spread.diag().sum());
    println!(
        "gaussian_mixture points={count} size={size} groups={groups} rounds={rounds} first={:.6} last={:.6} least={:.5} most={:.5} width={:.5}",
        fits[0],
        fits[rounds],
        shares().fold(1.0, f64::min),
        shares().fold(0.0, f64::max),
        widths.sum::<f64>()
    );
}

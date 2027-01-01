//! Fits many small Gaussian processes: it makes a covariance matrix for each group of
//! samples, factors it with Cholesky, and solves for the weights of the targets.
//!
//! The matrixmultiply crate makes the covariances. Then eight systems are solved side by
//! side, one in each lane, so every step of the plain method is one vector step.
use multiversion::multiversion;
use std::time::Instant;

const TARGETS: usize = 3;
const NOISE: f64 = 0.05;
const LANES: usize = 8;

/// One number of each of eight systems.
type Lanes = [f64; LANES];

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

struct Totals {
    log_sizes: f64,
    fit: f64,
    largest: f64,
    error: f64,
}

/// total -= a * b
#[inline(always)]
fn take(total: &mut Lanes, a: &Lanes, b: &Lanes) {
    for lane in 0..LANES {
        total[lane] -= a[lane] * b[lane];
    }
}

#[inline(always)]
fn times(a: &Lanes, b: &Lanes) -> Lanes {
    std::array::from_fn(|lane| a[lane] * b[lane])
}

/// The sum of the products, from four sums that don't wait for each other.
#[inline(always)]
fn dot(a: &[Lanes], b: &[Lanes]) -> Lanes {
    let mut sums = [[0.0; LANES]; 4];
    let (a_chunks, a_rest) = a.as_chunks::<4>();
    let (b_chunks, b_rest) = b[..a.len()].as_chunks::<4>();
    for (a, b) in a_chunks.iter().zip(b_chunks) {
        for i in 0..4 {
            for lane in 0..LANES {
                sums[i][lane] += a[i][lane] * b[i][lane];
            }
        }
    }
    for (a, b) in a_rest.iter().zip(b_rest) {
        for lane in 0..LANES {
            sums[0][lane] += a[lane] * b[lane];
        }
    }
    std::array::from_fn(|lane| sums[0][lane] + sums[1][lane] + sums[2][lane] + sums[3][lane])
}

/// Solves up to eight systems. Numbers of system s are at the same places of lane s.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn solve(matrix: &[Lanes], targets: &[Lanes], size: usize, used: usize, totals: &mut Totals) {
    // The upper triangle. Each finished row leaves the rows after it.
    let mut upper = matrix.to_vec();
    let mut inverses = vec![[0.0; LANES]; size];
    for k in 0..size {
        let (done, rest) = upper.split_at_mut((k + 1) * size);
        let row = &mut done[k * size + k..];
        let root = row[0].map(f64::sqrt);
        inverses[k] = root.map(|root| 1.0 / root);
        for value in row.iter_mut() {
            *value = times(value, &inverses[k]);
        }
        for value in &root[..used] {
            totals.log_sizes += 2.0 * value.ln();
        }
        for (i, below) in rest.chunks_exact_mut(size).enumerate() {
            let scale = row[i + 1];
            for (total, a) in below[k + 1 + i..].iter_mut().zip(&row[i + 1..]) {
                take(total, a, &scale);
            }
        }
    }
    for target in targets.chunks_exact(size) {
        let mut x = target.to_vec();
        for i in 0..size {
            let row = &upper[i * size..][..size];
            let found = times(&x[i], &inverses[i]);
            x[i] = found;
            for (total, a) in x[i + 1..].iter_mut().zip(&row[i + 1..]) {
                take(total, a, &found);
            }
        }
        for i in (0..size).rev() {
            let row = &upper[i * size..][..size];
            let known = dot(&row[i + 1..], &x[i + 1..]);
            let total = std::array::from_fn(|lane| x[i][lane] - known[lane]);
            x[i] = times(&total, &inverses[i]);
        }
        let mut fit = [0.0; LANES];
        let mut largest = [0.0f64; LANES];
        let mut error = [0.0f64; LANES];
        for i in 0..size {
            let back = dot(&matrix[i * size..][..size], &x);
            for lane in 0..LANES {
                fit[lane] += x[i][lane] * target[i][lane];
                largest[lane] = largest[lane].max(x[i][lane].abs());
                error[lane] = error[lane].max((back[lane] - target[i][lane]).abs());
            }
        }
        for lane in 0..used {
            totals.fit += fit[lane];
            totals.largest = totals.largest.max(largest[lane]);
            totals.error = totals.error.max(error[lane]);
        }
    }
}

/// matrix = samples * samples turned / width, with noise on the diagonal.
fn covariance(samples: &[f64], width: usize, matrix: &mut [f64]) {
    let size = samples.len() / width;
    assert!(matrix.len() == size * size && samples.len() == size * width);
    let (rows, columns) = (size as isize, width as isize);
    let (from, to) = (samples.as_ptr(), matrix.as_mut_ptr());
    let factor = 1.0 / width as f64;
    // SAFETY: both blocks have exactly the numbers that the shapes name.
    unsafe {
        matrixmultiply::dgemm(
            size, width, size, factor, from, columns, 1, from, 1, columns, 0.0, to, rows, 1,
        );
    }
    for value in matrix.iter_mut().step_by(size + 1) {
        *value += NOISE;
    }
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (systems, size) = (args[0], args[1]);
    let width = size + 4;
    let mut rng = Rng { state: 14057 };
    let mut numbers = |count| -> Vec<f64> { (0..count).map(|_| rng.unit() * 2.0 - 1.0).collect() };
    let samples = numbers(systems * size * width);
    let targets = numbers(systems * size * TARGETS);
    let started = Instant::now();
    let mut totals = Totals {
        log_sizes: 0.0,
        fit: 0.0,
        largest: 0.0,
        error: 0.0,
    };
    let mut matrix = vec![0.0; size * size];
    let mut matrix_lanes = vec![[0.0; LANES]; size * size];
    let mut target_lanes = vec![[0.0; LANES]; size * TARGETS];
    for first in (0..systems).step_by(LANES) {
        let used = LANES.min(systems - first);
        for lane in 0..LANES {
            // Lanes without a system of their own repeat the last one.
            let system = first + lane.min(used - 1);
            let samples = &samples[system * size * width..][..size * width];
            covariance(samples, width, &mut matrix);
            for (to, from) in matrix_lanes.iter_mut().zip(&matrix) {
                to[lane] = *from;
            }
            let targets = &targets[system * size * TARGETS..][..size * TARGETS];
            for (i, row) in targets.as_chunks::<TARGETS>().0.iter().enumerate() {
                for (target, value) in row.iter().enumerate() {
                    target_lanes[target * size + i][lane] = *value;
                }
            }
        }
        solve(&matrix_lanes, &target_lanes, size, used, &mut totals);
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    println!(
        "cholesky_solve systems={systems} size={size} log_size={:.6} fit={:.5} weight={:.5} exact={}",
        totals.log_sizes / systems as f64,
        totals.fit / systems as f64,
        totals.largest,
        totals.error < 0.00000001
    );
}

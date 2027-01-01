//! Trains one linear model on several workers at once. Each worker has its own data, and the
//! workers average their slopes by passing pieces around a ring, as Horovod does.
//!
//! A worker adds to the buffer it has just received and sends it on, so that pieces are
//! never copied and no memory is taken. The gemm crate multiplies.
use gemm::{gemm, Parallelism};
use multiversion::multiversion;
use std::ops::Range;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::thread;

const ROWS: usize = 32;
const BATCHES: usize = 4;
const SPEED: f32 = 0.4;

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

/// The channels to the next worker of the ring and from the one before.
struct Ring {
    rank: usize,
    workers: usize,
    next: SyncSender<Vec<f32>>,
    before: Receiver<Vec<f32>>,
}

impl Ring {
    /// The place of a piece of `length` numbers. Pieces are counted around the ring.
    fn piece(&self, length: usize, piece: usize) -> Range<usize> {
        length * piece / self.workers..length * (piece + 1) / self.workers
    }

    /// Sends a buffer on, and returns the one that comes in.
    fn exchange(&self, buffer: Vec<f32>) -> Vec<f32> {
        self.next.send(buffer).expect("a worker stopped early");
        self.before.recv().expect("a worker stopped early")
    }

    /// Adds the sum over all workers of their slopes, times a factor, to the weights.
    fn add_sum(&self, weights: &mut [f32], slopes: &[f32], factor: f32, buffer: &mut Vec<f32>) {
        let (workers, length) = (self.workers, slopes.len());
        // Pieces travel around the ring and grow on the way, until every worker has the
        // full sum of one piece.
        buffer.clear();
        buffer.extend_from_slice(&slopes[self.piece(length, self.rank)]);
        for turn in 0..workers - 1 {
            *buffer = self.exchange(std::mem::take(buffer));
            let piece = (self.rank + 2 * workers - turn - 1) % workers;
            add(buffer, &slopes[self.piece(length, piece)], 1.0);
        }
        // Then the full sums travel around once more.
        let piece = self.piece(length, (self.rank + 1) % workers);
        add(&mut weights[piece], buffer, factor);
        for turn in 0..workers - 1 {
            *buffer = self.exchange(std::mem::take(buffer));
            let piece = self.piece(length, (self.rank + workers - turn) % workers);
            add(&mut weights[piece], buffer, factor);
        }
    }
}

/// values += factor * others
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn add(values: &mut [f32], others: &[f32], factor: f32) {
    for (value, other) in values.iter_mut().zip(others) {
        *value += factor * other;
    }
}

struct Report {
    weights: Vec<f32>,
    /// The mean loss on the worker's own rows at the first and at the last step.
    first: f64,
    last: f64,
}

fn work(ring: Ring, inputs: usize, outputs: usize, steps: usize) -> Report {
    // The same seed gives every worker the same hidden answer.
    let truth = numbers(inputs * outputs, 2.0, &mut Rng { state: 30011 });
    let mut rng = Rng {
        state: 30011 + 1000 * (ring.rank as i64 + 1),
    };
    let shape = [ROWS, inputs, outputs];
    let batches: Vec<(Vec<f32>, Vec<f32>)> = (0..BATCHES)
        .map(|_| {
            let x = numbers(ROWS * inputs, 2.0, &mut rng);
            let mut targets = numbers(ROWS * outputs, 0.2, &mut rng);
            let answer = (&truth[..], 1, outputs);
            multiply(&mut targets, true, 1.0, (&x, 1, inputs), answer, shape);
            (x, targets)
        })
        .collect();
    let mut weights = vec![0.0; inputs * outputs];
    let mut slopes = vec![0.0; inputs * outputs];
    let mut errors = vec![0.0; ROWS * outputs];
    let mut buffer = Vec::with_capacity((inputs * outputs).div_ceil(ring.workers));
    let mut losses = Vec::with_capacity(steps);
    for step in 0..steps {
        let (x, targets) = &batches[step % BATCHES];
        let learned = (&weights[..], 1, outputs);
        multiply(&mut errors, false, 1.0, (x, 1, inputs), learned, shape);
        add(&mut errors, targets, -1.0);
        losses.push(mean_square(&errors));
        multiply(
            &mut slopes,
            false,
            1.0,
            (x, inputs, 1),
            (&errors, 1, outputs),
            [inputs, ROWS, outputs],
        );
        let factor = -SPEED / (ROWS * ring.workers) as f32;
        ring.add_sum(&mut weights, &slopes, factor, &mut buffer);
    }
    Report {
        weights,
        first: losses[0],
        last: losses[steps - 1],
    }
}

#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn mean_square(values: &[f32]) -> f64 {
    let mut lanes = [0.0f64; 16];
    let (chunks, rest) = values.as_chunks::<16>();
    for chunk in chunks {
        for lane in 0..16 {
            lanes[lane] += (chunk[lane] * chunk[lane]) as f64;
        }
    }
    let rest: f64 = rest.iter().map(|value| (value * value) as f64).sum();
    (lanes.iter().sum::<f64>() + rest) / values.len() as f64
}

fn train(workers: usize, inputs: usize, outputs: usize, steps: usize) -> Vec<Report> {
    let (mut senders, receivers): (Vec<_>, Vec<_>) = (0..workers).map(|_| sync_channel(2)).unzip();
    // Worker r sends to the channel that worker r + 1 reads.
    senders.rotate_left(1);
    thread::scope(|scope| {
        let threads: Vec<_> = senders
            .into_iter()
            .zip(receivers)
            .enumerate()
            .map(|(rank, (next, before))| {
                let ring = Ring {
                    rank,
                    workers,
                    next,
                    before,
                };
                scope.spawn(move || work(ring, inputs, outputs, steps))
            })
            .collect();
        threads
            .into_iter()
            .map(|thread| thread.join().expect("a worker failed"))
            .collect()
    })
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (workers, inputs, outputs, steps) = (args[0], args[1], args[2], args[3]);
    let reports = train(workers, inputs, outputs, steps);
    let mean = |loss: fn(&Report) -> f64| reports.iter().map(loss).sum::<f64>() / workers as f64;
    let weights = &reports[0].weights;
    println!(
        "ring_allreduce workers={workers} numbers={} steps={steps} first={:.4} last={:.5} size={:.5} same={}",
        weights.len(),
        mean(|report| report.first),
        mean(|report| report.last),
        mean_square(weights),
        reports.iter().all(|report| report.weights == *weights)
    );
}

//! Trains one linear model on several workers at once. Each worker has its own data, and the
//! workers average their slopes by passing pieces around a ring, as Horovod does.
use ndarray::Array2;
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

/// Numbers between -scale / 2 and scale / 2.
fn random_matrix(rows: usize, columns: usize, scale: f64, rng: &mut Rng) -> Array2<f32> {
    Array2::from_shape_simple_fn((rows, columns), || ((rng.unit() - 0.5) * scale) as f32)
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

    fn send(&self, values: &[f32], piece: usize) {
        let part = values[self.piece(values.len(), piece)].to_vec();
        self.next.send(part).expect("a worker stopped early");
    }

    fn receive(&self) -> Vec<f32> {
        self.before.recv().expect("a worker stopped early")
    }

    /// Replaces the values of every worker by their mean over all workers.
    fn average(&self, values: &mut [f32]) {
        let (workers, length) = (self.workers, values.len());
        // Pieces travel around the ring and grow on the way, until every worker has the
        // full sum of one piece.
        for turn in 0..workers - 1 {
            self.send(values, (self.rank + workers - turn) % workers);
            let piece = (self.rank + 2 * workers - turn - 1) % workers;
            let part = &mut values[self.piece(length, piece)];
            for (value, other) in part.iter_mut().zip(self.receive()) {
                *value += other;
            }
        }
        // Then the full sums travel around once more.
        for turn in 0..workers - 1 {
            self.send(values, (self.rank + 1 + workers - turn) % workers);
            let piece = (self.rank + workers - turn) % workers;
            values[self.piece(length, piece)].copy_from_slice(&self.receive());
        }
        for value in values {
            *value /= workers as f32;
        }
    }
}

struct Report {
    weights: Array2<f32>,
    /// The mean loss on the worker's own rows at the first and at the last step.
    first: f64,
    last: f64,
}

fn work(ring: Ring, inputs: usize, outputs: usize, steps: usize) -> Report {
    // The same seed gives every worker the same hidden answer.
    let truth = random_matrix(inputs, outputs, 2.0, &mut Rng { state: 30011 });
    let mut rng = Rng {
        state: 30011 + 1000 * (ring.rank as i64 + 1),
    };
    let batches: Vec<(Array2<f32>, Array2<f32>)> = (0..BATCHES)
        .map(|_| {
            let x = random_matrix(ROWS, inputs, 2.0, &mut rng);
            let targets = x.dot(&truth) + random_matrix(ROWS, outputs, 0.2, &mut rng);
            (x, targets)
        })
        .collect();
    let mut weights = Array2::zeros((inputs, outputs));
    let mut losses = Vec::with_capacity(steps);
    for step in 0..steps {
        let (x, targets) = &batches[step % BATCHES];
        let errors = x.dot(&weights) - targets;
        losses.push(mean_square(&errors));
        let mut slopes = x.t().dot(&errors) / ROWS as f32;
        ring.average(slopes.as_slice_mut().unwrap());
        weights.scaled_add(-SPEED, &slopes);
    }
    Report {
        weights,
        first: losses[0],
        last: losses[steps - 1],
    }
}

fn mean_square(values: &Array2<f32>) -> f64 {
    let squares = values.iter().map(|value| (value * value) as f64);
    squares.sum::<f64>() / values.len() as f64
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
        reports.iter().all(|report| report.weights == weights)
    );
}

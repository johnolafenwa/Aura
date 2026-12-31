//! Finds the loss of a classifier's scores and its slope for every score, then moves the
//! scores down the slope, as the last step of training does.
use std::time::Instant;

const SMOOTHING: f32 = 0.1;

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

struct Batch {
    logits: Vec<f32>,
    /// The right class of each row. Rows without one are padding and don't count.
    targets: Vec<Option<usize>>,
}

fn make_batch(rows: usize, classes: usize, rng: &mut Rng) -> Batch {
    let mut logits = Vec::with_capacity(rows * classes);
    let mut targets = Vec::new();
    for row in 0..rows {
        for _ in 0..classes {
            logits.push((rng.unit() * 10.0 - 5.0) as f32);
        }
        let target = rng.next() as usize % classes;
        if rng.next() % 8 == 0 {
            targets.push(None);
        } else {
            logits[row * classes + target] += 4.0;
            targets.push(Some(target));
        }
    }
    Batch { logits, targets }
}

struct Slope {
    loss: f64,
    right: usize,
    gradient: Vec<f32>,
}

/// Cross-entropy with label smoothing: the right class should get 0.9 of the chance and
/// all classes share the rest. The slope is the chance less that target.
fn cross_entropy(logits: &[f32], targets: &[Option<usize>]) -> Slope {
    let classes = logits.len() / targets.len();
    let used = targets.iter().flatten().count();
    let share = 1.0 / used as f32;
    let even = SMOOTHING / classes as f32;
    let mut gradient = vec![0.0; logits.len()];
    let mut loss = 0.0;
    let mut right = 0;
    for ((logits, gradient), target) in logits
        .chunks_exact(classes)
        .zip(gradient.chunks_exact_mut(classes))
        .zip(targets)
    {
        let Some(target) = *target else { continue };
        let mut best = 0;
        for (column, &logit) in logits.iter().enumerate() {
            if logit > logits[best] {
                best = column;
            }
        }
        if best == target {
            right += 1;
        }
        let top = logits[best];
        let mut total = 0.0;
        let mut shifted_sum = 0.0;
        for (slope, logit) in gradient.iter_mut().zip(logits) {
            let shifted = logit - top;
            *slope = shifted.exp();
            total += *slope;
            shifted_sum += shifted;
        }
        let log_total = f32::ln(total);
        let own = log_total - (logits[target] - top);
        let average = log_total - shifted_sum / classes as f32;
        loss += ((1.0 - SMOOTHING) * own + SMOOTHING * average) as f64;
        for slope in gradient.iter_mut() {
            *slope = (*slope / total - even) * share;
        }
        gradient[target] -= (1.0 - SMOOTHING) * share;
    }
    Slope {
        loss: loss / used as f64,
        right,
        gradient,
    }
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (rows, classes, rounds) = (args[0], args[1], args[2]);
    let mut rng = Rng { state: 10007 };
    let Batch {
        mut logits,
        targets,
    } = make_batch(rows, classes, &mut rng);
    let speed = 2.0 * rows as f32;
    let started = Instant::now();
    let mut losses = Vec::new();
    let mut right = 0;
    let mut size = 0.0;
    for _ in 0..rounds {
        let slope = cross_entropy(&logits, &targets);
        losses.push(slope.loss);
        right += slope.right;
        size = slope
            .gradient
            .iter()
            .map(|value| (value * value) as f64)
            .sum::<f64>()
            .sqrt();
        for (logit, slope) in logits.iter_mut().zip(&slope.gradient) {
            *logit -= slope * speed;
        }
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let square: f64 = logits.iter().map(|value| (value * value) as f64).sum();
    println!(
        "cross_entropy rows={rows} classes={classes} rounds={rounds} first={:.4} last={:.4} right={right} slope={size:.5} square={:.4}",
        losses[0],
        losses[rounds - 1],
        square / logits.len() as f64
    );
}

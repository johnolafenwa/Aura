//! Averages the best checkpoints of a training run, and keeps a moving average of all of them.
//!
//! The weights of a checkpoint lie in one block of memory. Both averages and all distances
//! are worked out together for a small part of the weights at a time, which stays in the
//! cache, in loops that the compiler turns into AVX2 where the CPU has it.
use std::time::Instant;

const PART: usize = 2048;
const LANES: usize = 8;

struct Rng {
    state: u64,
}

impl Rng {
    fn next(&mut self) -> u64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Checkpoint {
    step: usize,
    loss: f64,
    weights: Vec<f32>,
}

/// The number of tensors, and of weights in all of them.
fn model_size(layers: usize, width: usize) -> (usize, usize) {
    let layer = 4 * (width * width + width) + 8 * width * width + width;
    (1 + layers * 11, 1000 * width + layers * layer)
}

/// Every checkpoint is the one before it with a small random change to each weight.
fn train(size: usize, count: usize, rng: &mut Rng) -> Vec<Checkpoint> {
    let mut weights: Vec<f32> = (0..size)
        .map(|_| (rng.next() as i32 % 200001 - 100000) as f32 / 1048576.0)
        .collect();
    (0..count)
        .map(|i| {
            weights = weights
                .iter()
                .map(|value| value + (rng.next() as i32 % 4001 - 2000) as f32 / 1048576.0)
                .collect();
            Checkpoint {
                step: 1000 * (i + 1),
                loss: 3.0 - i as f64 * 0.05 + (rng.next() % 1000) as f64 / 2000.0,
                weights: weights.clone(),
            }
        })
        .collect()
}

#[inline(always)]
fn squared_distance(a: &[f32], b: &[f32], total: &mut [f64; LANES]) {
    for (a, b) in a.chunks(LANES).zip(b.chunks(LANES)) {
        for i in 0..a.len().min(b.len()).min(LANES) {
            let difference = (a[i] - b[i]) as f64;
            total[i] += difference * difference;
        }
    }
}

struct Averages {
    mean: Vec<f32>,
    moving: Vec<f32>,
    /// Squared distances from the mean to each chosen checkpoint and to the moving average.
    spread: Vec<[f64; LANES]>,
    apart: [f64; LANES],
}

/// `parts` holds how much each checkpoint moves the moving average.
#[inline(always)]
fn average(checkpoints: &[Checkpoint], chosen: &[&Checkpoint], parts: &[f32]) -> Averages {
    let size = checkpoints[0].weights.len();
    let mut result = Averages {
        mean: Vec::with_capacity(size),
        moving: Vec::with_capacity(size),
        spread: vec![[0.0; LANES]; chosen.len()],
        apart: [0.0; LANES],
    };
    let mut sums = [0f64; PART];
    let mut mean = [0f32; PART];
    let mut moving = [0f32; PART];
    for start in (0..size).step_by(PART) {
        let range = start..size.min(start + PART);
        let count = range.len();
        let (sums, mean) = (&mut sums[..count], &mut mean[..count]);
        let moving = &mut moving[..count];
        sums.fill(0.0);
        for checkpoint in chosen {
            for (sum, value) in sums.iter_mut().zip(&checkpoint.weights[range.clone()]) {
                *sum += *value as f64;
            }
        }
        for (mean, sum) in mean.iter_mut().zip(sums) {
            *mean = (*sum / chosen.len() as f64) as f32;
        }
        moving.copy_from_slice(&checkpoints[0].weights[range.clone()]);
        for (checkpoint, part) in checkpoints.iter().zip(parts).skip(1) {
            for (average, value) in moving.iter_mut().zip(&checkpoint.weights[range.clone()]) {
                *average += (value - *average) * part;
            }
        }
        for (checkpoint, total) in chosen.iter().zip(&mut result.spread) {
            squared_distance(&checkpoint.weights[range.clone()], mean, total);
        }
        squared_distance(mean, moving, &mut result.apart);
        result.mean.extend_from_slice(mean);
        result.moving.extend_from_slice(moving);
    }
    result
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn average_avx2(checkpoints: &[Checkpoint], chosen: &[&Checkpoint], parts: &[f32]) -> Averages {
    average(checkpoints, chosen, parts)
}

fn average_on_this_cpu(
    checkpoints: &[Checkpoint],
    chosen: &[&Checkpoint],
    parts: &[f32],
) -> Averages {
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") {
        // SAFETY: the CPU has AVX2.
        return unsafe { average_avx2(checkpoints, chosen, parts) };
    }
    average(checkpoints, chosen, parts)
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|a| a.parse().unwrap())
        .collect();
    let (tensors, size) = model_size(args[0], args[1]);
    let checkpoints = train(size, args[2], &mut Rng { state: 320 });

    let started = Instant::now();
    let mut chosen: Vec<&Checkpoint> = checkpoints.iter().collect();
    chosen.sort_by(|a, b| a.loss.total_cmp(&b.loss));
    chosen.truncate(args[2] / 2);
    let parts: Vec<f32> = (0..args[2])
        .map(|i| (1.0 - f64::min(0.9, (1 + i) as f64 / (10 + i) as f64)) as f32)
        .collect();
    let averages = average_on_this_cpu(&checkpoints, &chosen, &parts);
    let length = |squares: &[f64; LANES]| squares.iter().sum::<f64>().sqrt();
    let spread: f64 = averages.spread.iter().map(length).sum();
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let steps: Vec<String> = chosen.iter().map(|c| c.step.to_string()).collect();
    let mut checksum = 0;
    for value in averages.mean.iter().chain(&averages.moving) {
        checksum = (checksum * 31 + (value * 16777216.0) as i64 + 1000000007) % 1000000007;
    }
    println!(
        "checkpoint_average tensors={tensors} kept={} spread={:.4} apart={:.4} checksum={checksum}",
        steps.join(","),
        spread / chosen.len() as f64,
        length(&averages.apart)
    );
}

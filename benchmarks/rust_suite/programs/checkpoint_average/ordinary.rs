//! Averages the best checkpoints of a training run, and keeps a moving average of all of them.
//!
//! Both averages are sets of weights by name. The program reports how far the kept
//! checkpoints lie from their average, and how far the two averages lie apart.
use std::collections::HashMap;
use std::time::Instant;

type Weights = HashMap<String, Vec<f32>>;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Checkpoint {
    step: usize,
    loss: f64,
    weights: Weights,
}

fn tensor_sizes(layers: usize, width: usize) -> Vec<(String, usize)> {
    let mut sizes = vec![("embedding.weight".to_string(), 1000 * width)];
    for layer in 0..layers {
        for name in ["query", "key", "value", "output"] {
            let start = format!("layers.{layer}.attention.{name}");
            sizes.push((format!("{start}.weight"), width * width));
            sizes.push((format!("{start}.bias"), width));
        }
        sizes.push((format!("layers.{layer}.mlp.up.weight"), 4 * width * width));
        sizes.push((format!("layers.{layer}.mlp.down.weight"), 4 * width * width));
        sizes.push((format!("layers.{layer}.norm.weight"), width));
    }
    sizes
}

/// Every checkpoint is the one before it with a small random change to each weight.
fn train(sizes: &[(String, usize)], count: usize, rng: &mut Rng) -> Vec<Checkpoint> {
    let mut weights = Weights::new();
    for (name, size) in sizes {
        let values = (0..*size)
            .map(|_| (rng.next() % 200001 - 100000) as f32 / 1048576.0)
            .collect();
        weights.insert(name.clone(), values);
    }
    let mut checkpoints = Vec::new();
    for i in 0..count {
        for (name, _) in sizes {
            for value in weights.get_mut(name).unwrap() {
                *value += (rng.next() % 4001 - 2000) as f32 / 1048576.0;
            }
        }
        checkpoints.push(Checkpoint {
            step: 1000 * (i + 1),
            loss: 3.0 - i as f64 * 0.05 + (rng.next() % 1000) as f64 / 2000.0,
            weights: weights.clone(),
        });
    }
    checkpoints
}

/// The checkpoints with the lowest loss, best first.
fn choose(checkpoints: &[Checkpoint], keep: usize) -> Vec<&Checkpoint> {
    let mut order: Vec<&Checkpoint> = checkpoints.iter().collect();
    order.sort_by(|a, b| a.loss.total_cmp(&b.loss));
    order.truncate(keep);
    order
}

/// Sums in f64, so that the order of the checkpoints does not matter.
fn average(chosen: &[&Checkpoint]) -> Weights {
    let mut result = Weights::new();
    for (name, first) in &chosen[0].weights {
        let mut sums = vec![0f64; first.len()];
        for checkpoint in chosen {
            for (sum, value) in sums.iter_mut().zip(&checkpoint.weights[name]) {
                *sum += *value as f64;
            }
        }
        let count = chosen.len() as f64;
        let mean = sums.iter().map(|sum| (sum / count) as f32).collect();
        result.insert(name.clone(), mean);
    }
    result
}

/// The first checkpoints count for more, so that the start of the run is soon forgotten.
fn moving_average(checkpoints: &[Checkpoint], decay: f64) -> Weights {
    let mut result = checkpoints[0].weights.clone();
    for (i, checkpoint) in checkpoints.iter().enumerate().skip(1) {
        let kept = decay.min((1 + i) as f64 / (10 + i) as f64);
        let part = (1.0 - kept) as f32;
        for (name, values) in &checkpoint.weights {
            for (average, value) in result.get_mut(name).unwrap().iter_mut().zip(values) {
                *average += (value - *average) * part;
            }
        }
    }
    result
}

fn distance(a: &Weights, b: &Weights) -> f64 {
    let mut total = 0.0;
    for (name, values) in a {
        for (x, y) in values.iter().zip(&b[name]) {
            let difference = (x - y) as f64;
            total += difference * difference;
        }
    }
    total.sqrt()
}

fn checksum(sizes: &[(String, usize)], weights: &Weights, start: i64) -> i64 {
    let mut sum = start;
    for (name, _) in sizes {
        for value in &weights[name] {
            sum = (sum * 31 + (value * 16777216.0) as i64 + 1000000007) % 1000000007;
        }
    }
    sum
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|a| a.parse().unwrap())
        .collect();
    let sizes = tensor_sizes(args[0], args[1]);
    let checkpoints = train(&sizes, args[2], &mut Rng { state: 320 });

    let started = Instant::now();
    let chosen = choose(&checkpoints, args[2] / 2);
    let mean = average(&chosen);
    let moving = moving_average(&checkpoints, 0.9);
    let spread: f64 = chosen.iter().map(|c| distance(&c.weights, &mean)).sum();
    let apart = distance(&mean, &moving);
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let steps: Vec<String> = chosen.iter().map(|c| c.step.to_string()).collect();
    println!(
        "checkpoint_average tensors={} kept={} spread={:.4} apart={apart:.4} checksum={}",
        mean.len(),
        steps.join(","),
        spread / chosen.len() as f64,
        checksum(&sizes, &moving, checksum(&sizes, &mean, 0))
    );
}

//! Learns which customers leave with logistic regression, eight rows at a time in one
//! pass, with the wide crate's lanes.
use wide::f64x8;

const FEATURES: usize = 16;
const LANES: usize = 8;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

impl Rng {
    fn unit(&mut self) -> f64 {
        self.next() as f64 / 2147483647.0
    }
}

/// Eight rows, one group of lanes for each feature. Rows past the end are not counted.
struct Block {
    inputs: [f64x8; FEATURES],
    labels: f64x8,
    used: f64x8,
}

fn guess(block: &Block, weights: &[f64; FEATURES]) -> f64x8 {
    let mut score = f64x8::splat(0.0);
    for (input, weight) in block.inputs.iter().zip(weights) {
        score += *input * f64x8::splat(*weight);
    }
    f64x8::splat(1.0) / ((-score).exp() + f64x8::splat(1.0))
}

fn main() {
    let rows: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let rounds: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 113 };
    let mut truth = [0.0; FEATURES];
    truth.fill_with(|| rng.unit() * 2.0 - 1.0);
    let zero = f64x8::splat(0.0);
    let mut blocks = Vec::with_capacity(rows.div_ceil(LANES));
    for first in (0..rows).step_by(LANES) {
        let mut inputs = [[0.0; LANES]; FEATURES];
        let mut labels = [0.0; LANES];
        let mut used = [0.0; LANES];
        for lane in 0..LANES.min(rows - first) {
            let mut score = rng.unit() - 0.5;
            for (input, weight) in inputs.iter_mut().zip(&truth) {
                input[lane] = rng.unit() * 2.0 + 3.0;
                score += weight * (input[lane] - 4.0);
            }
            labels[lane] = (score > 0.0) as u8 as f64;
            used[lane] = 1.0;
        }
        blocks.push(Block {
            inputs: inputs.map(f64x8::from),
            labels: labels.into(),
            used: used.into(),
        });
    }
    for feature in 0..FEATURES {
        let sum: f64x8 = blocks.iter().map(|block| block.inputs[feature]).sum();
        let mean = f64x8::splat(sum.reduce_add() / rows as f64);
        let mut squares = zero;
        for block in &mut blocks {
            let centered = (block.inputs[feature] - mean) * block.used;
            block.inputs[feature] = centered;
            squares += centered * centered;
        }
        let scale = f64x8::splat(1.0 / (squares.reduce_add() / rows as f64).sqrt());
        for block in &mut blocks {
            block.inputs[feature] *= scale;
        }
    }
    let mut weights = [0.0; FEATURES];
    let mut loss = 0.0;
    for _ in 0..rounds {
        let mut slope = [zero; FEATURES];
        let mut squares = zero;
        for block in &blocks {
            let error = (guess(block, &weights) - block.labels) * block.used;
            squares += error * error;
            for (slope, input) in slope.iter_mut().zip(&block.inputs) {
                *slope += *input * error;
            }
        }
        loss = squares.reduce_add() / rows as f64;
        for (weight, slope) in weights.iter_mut().zip(&slope) {
            *weight -= slope.reduce_add() * 0.5 / rows as f64;
        }
    }
    let mut right = 0.0;
    for block in &blocks {
        let error = (guess(block, &weights) - block.labels).abs();
        let hit = error.simd_lt(f64x8::splat(0.5)).select(block.used, zero);
        right += hit.reduce_add();
    }
    let norm: f64 = weights.iter().map(|weight| weight * weight).sum();
    println!(
        "churn_regression rows={rows} rounds={rounds} loss={loss:.9} right={right} norm={norm:.9}"
    );
}

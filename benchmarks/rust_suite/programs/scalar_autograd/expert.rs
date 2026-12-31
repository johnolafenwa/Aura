//! Trains a small neural network. The slopes of this network are known formulas, so there
//! is no graph: each layer is worked out for eight points at a time.
use multiversion::multiversion;

const LANES: usize = 8;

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

/// exp for x from -700 to 700, from its series. It has no branch, so that loops over it
/// turn into vector code.
#[inline(always)]
fn exp(x: f64) -> f64 {
    let shifted = x * std::f64::consts::LOG2_E + 6755399441055744.0;
    let n = shifted - 6755399441055744.0;
    let r = x - n * 0.693_147_180_369_123_8 - n * 1.908_214_929_270_587_7e-10;
    let mut p = 1.0 / 479001600.0;
    for factorial in [
        39916800.0, 3628800.0, 362880.0, 40320.0, 5040.0, 720.0, 120.0, 24.0, 6.0, 2.0, 1.0, 1.0,
    ] {
        p = p * r + 1.0 / factorial;
    }
    p * f64::from_bits((shifted.to_bits() << 52).wrapping_add(1023 << 52))
}

#[inline(always)]
fn tanh(x: f64) -> f64 {
    1.0 - 2.0 / (exp(2.0 * x.clamp(-20.0, 20.0)) + 1.0)
}

/// The weights of a neuron are next to each other, with its bias after them.
struct Layer {
    inputs: usize,
    weights: Vec<f64>,
    slopes: Vec<f64>,
}

struct Block {
    inputs: [Lanes; 2],
    labels: Lanes,
}

#[inline(always)]
fn forward(layer: &Layer, inputs: &[Lanes], outputs: &mut [Lanes]) {
    for (weights, output) in layer.weights.chunks_exact(layer.inputs + 1).zip(outputs) {
        let mut total = [weights[layer.inputs]; LANES];
        for (weight, input) in weights.iter().zip(inputs) {
            for lane in 0..LANES {
                total[lane] += weight * input[lane];
            }
        }
        *output = total.map(tanh);
    }
}

/// Turns the slopes of the outputs into those of the weights and the inputs.
#[inline(always)]
fn backward(
    layer: &mut Layer,
    inputs: &[Lanes],
    outputs: &[Lanes],
    after: &[Lanes],
    before: &mut [Lanes],
) {
    before.fill([0.0; LANES]);
    let size = layer.inputs + 1;
    let rows = layer
        .weights
        .chunks_exact(size)
        .zip(layer.slopes.chunks_exact_mut(size));
    for (((weights, slopes), output), after) in rows.zip(outputs).zip(after) {
        let mut slope = [0.0; LANES];
        for lane in 0..LANES {
            slope[lane] = after[lane] * (1.0 - output[lane] * output[lane]);
        }
        slopes[layer.inputs] += slope.iter().sum::<f64>();
        for i in 0..layer.inputs {
            let mut total = 0.0;
            for lane in 0..LANES {
                before[i][lane] += slope[lane] * weights[i];
                total += slope[lane] * inputs[i][lane];
            }
            slopes[i] += total;
        }
    }
}

/// One round over every point. Returns the loss and how many points are right.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn round(
    layers: &mut [Layer; 3],
    blocks: &[Block],
    count: usize,
    values: &mut [Vec<Lanes>; 6],
) -> (f64, usize) {
    let [a, b, output, after_a, after_b, unused] = values;
    let (mut loss, mut right) = (0.0, 0);
    for (at, block) in blocks.iter().enumerate() {
        let used = LANES.min(count - at * LANES);
        forward(&layers[0], &block.inputs, a);
        forward(&layers[1], a, b);
        forward(&layers[2], b, output);
        let mut after = [[0.0; LANES]];
        for lane in 0..used {
            let error = output[0][lane] - block.labels[lane];
            loss += error * error;
            right += (output[0][lane] * block.labels[lane] > 0.0) as usize;
            after[0][lane] = 2.0 * error / count as f64;
        }
        backward(&mut layers[2], b, output, &after, after_b);
        backward(&mut layers[1], a, b, after_b, after_a);
        backward(&mut layers[0], &block.inputs, a, after_a, unused);
    }
    for layer in layers {
        for (weight, slope) in layer.weights.iter_mut().zip(&mut layer.slopes) {
            *weight -= 0.2 * std::mem::take(slope);
        }
    }
    (loss / count as f64, right)
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (count, hidden, rounds) = (args[0], args[1], args[2]);
    let mut rng = Rng { state: 17011 };
    let mut blocks: Vec<Block> = Vec::new();
    for i in 0..count {
        let angle = rng.unit() * std::f64::consts::PI;
        let x = angle.cos() + (rng.unit() - 0.5) * 0.3;
        let y = angle.sin() + (rng.unit() - 0.5) * 0.3;
        let lane = i % LANES;
        if lane == 0 {
            blocks.push(Block {
                inputs: [[0.0; LANES]; 2],
                labels: [0.0; LANES],
            });
        }
        let block = blocks.last_mut().unwrap();
        let (x, y, label) = [(x, y, 0.9), (1.0 - x, 0.5 - y, -0.9)][i % 2];
        block.inputs[0][lane] = x;
        block.inputs[1][lane] = y;
        block.labels[lane] = label;
    }
    let mut layers = [(2, hidden), (hidden, hidden), (hidden, 1)].map(|(inputs, outputs)| {
        let mut weights = Vec::new();
        for _ in 0..outputs {
            weights.extend((0..inputs).map(|_| rng.unit() * 2.0 - 1.0));
            weights.push(0.0);
        }
        Layer {
            inputs,
            slopes: vec![0.0; weights.len()],
            weights,
        }
    });
    let mut values = [hidden, hidden, 1, hidden, hidden, 2].map(|size| vec![[0.0; LANES]; size]);
    let (mut first, mut last, mut right) = (0.0, 0.0, 0);
    for at in 0..rounds {
        (last, right) = round(&mut layers, &blocks, count, &mut values);
        if at == 0 {
            first = last;
        }
    }
    let weights = layers.iter().flat_map(|layer| &layer.weights);
    let size: f64 = weights.clone().map(|weight| weight * weight).sum();
    // What the graph of the other versions would hold.
    let products = 2 * hidden + hidden * hidden + hidden;
    let nodes = weights.count() + 3 + count * (2 + 2 * products + 2 * hidden + 1 + 4);
    println!(
        "scalar_autograd points={count} hidden={hidden} rounds={rounds} nodes={} first={first:.6} last={last:.6} right={right} size={size:.5}",
        nodes * rounds
    );
}

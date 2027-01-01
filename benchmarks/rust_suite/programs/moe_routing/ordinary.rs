//! Runs a mixture-of-experts layer: a gate picks two experts for each token, tokens are
//! grouped by expert, and the weighted answers go back to their tokens.
use ndarray::{Array2, Axis};
use std::time::Instant;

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

struct Expert {
    widen: Array2<f32>,
    narrow: Array2<f32>,
}

impl Expert {
    fn forward(&self, x: &Array2<f32>) -> Array2<f32> {
        x.dot(&self.widen)
            .mapv(|value| value.max(0.0))
            .dot(&self.narrow)
    }
}

/// One token sent to one expert.
struct Visit {
    token: usize,
    weight: f32,
}

/// The two best experts of each token, with weights that add up to one. Each expert gets
/// the list of its tokens.
fn route(scores: &Array2<f32>) -> Vec<Vec<Visit>> {
    let experts = scores.ncols();
    let mut visits: Vec<Vec<Visit>> = (0..experts).map(|_| Vec::new()).collect();
    for (token, scores) in scores.rows().into_iter().enumerate() {
        let (mut first, mut second) = if scores[1] > scores[0] {
            (1, 0)
        } else {
            (0, 1)
        };
        for expert in 2..experts {
            if scores[expert] > scores[first] {
                second = first;
                first = expert;
            } else if scores[expert] > scores[second] {
                second = expert;
            }
        }
        let gap = (scores[second] - scores[first]) as f64;
        let share = 1.0 / (1.0 + gap.exp());
        visits[first].push(Visit {
            token,
            weight: share as f32,
        });
        visits[second].push(Visit {
            token,
            weight: (1.0 - share) as f32,
        });
    }
    visits
}

struct MixtureLayer {
    gate: Array2<f32>,
    experts: Vec<Expert>,
    /// How many visits each expert had.
    loads: Vec<usize>,
}

impl MixtureLayer {
    fn new(width: usize, count: usize, rng: &mut Rng) -> MixtureLayer {
        let scale = 3.0 / (width as f64).sqrt();
        let experts = (0..count)
            .map(|_| Expert {
                widen: random_matrix(width, 2 * width, scale, rng),
                narrow: random_matrix(2 * width, width, scale, rng),
            })
            .collect();
        MixtureLayer {
            gate: random_matrix(width, count, scale, rng),
            experts,
            loads: vec![0; count],
        }
    }

    fn forward(&mut self, x: &Array2<f32>) -> Array2<f32> {
        let visits = route(&x.dot(&self.gate));
        let mut result = Array2::zeros(x.raw_dim());
        for ((group, expert), load) in visits.iter().zip(&self.experts).zip(&mut self.loads) {
            if group.is_empty() {
                continue;
            }
            *load += group.len();
            let tokens: Vec<usize> = group.iter().map(|visit| visit.token).collect();
            let outputs = expert.forward(&x.select(Axis(0), &tokens));
            for (visit, output) in group.iter().zip(outputs.rows()) {
                result
                    .row_mut(visit.token)
                    .scaled_add(visit.weight, &output);
            }
        }
        result
    }
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (tokens, width, experts) = (args[0], args[1], args[2]);
    let mut rng = Rng { state: 16087 };
    let mut layers: Vec<MixtureLayer> = (0..3)
        .map(|_| MixtureLayer::new(width, experts, &mut rng))
        .collect();
    let mut x = random_matrix(tokens, width, 2.0, &mut rng);
    let started = Instant::now();
    for layer in &mut layers {
        let change = layer.forward(&x);
        x = x + change * 0.5;
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let loads = layers.iter().flat_map(|layer| &layer.loads);
    let square: f64 = x.iter().map(|value| (value * value) as f64).sum();
    let sum: f64 = x.iter().map(|&value| value as f64).sum();
    println!(
        "moe_routing tokens={tokens} width={width} experts={experts} least={} most={} square={:.4} mean={:.5} peak={:.3}",
        loads.clone().min().unwrap(),
        loads.max().unwrap(),
        square / x.len() as f64,
        sum / x.len() as f64,
        x.iter().fold(0.0f32, |peak, value| peak.max(value.abs()))
    );
}

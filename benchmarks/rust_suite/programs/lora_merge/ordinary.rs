//! Merges LoRA adapters into the weights of a small transformer, so that the model runs
//! without them.
//!
//! An adapter holds two thin matrices for each weight that it changes. Their product, times
//! the scale of the adapter, is added to the weight. Attention weights are stored turned
//! around, as GPT-2 does, so their change is turned around too.
use ndarray::Array2;
use std::time::Instant;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// Whole numbers from -limit to limit, divided by `unit`. An f32 holds them exactly.
fn random_matrix(shape: (usize, usize), limit: i64, unit: f32, rng: &mut Rng) -> Array2<f32> {
    Array2::from_shape_simple_fn(shape, || {
        (rng.next() % (2 * limit + 1) - limit) as f32 / unit
    })
}

struct Weight {
    name: String,
    /// Inputs by outputs when turned, and outputs by inputs otherwise.
    values: Array2<f32>,
    turned: bool,
}

struct Factors {
    /// The place of the weight in the model.
    weight: usize,
    /// Rank by inputs.
    down: Array2<f32>,
    /// Outputs by rank.
    up: Array2<f32>,
}

struct Adapter {
    rank: usize,
    alpha: f32,
    factors: Vec<Factors>,
}

fn make_model(layers: usize, width: usize, rng: &mut Rng) -> Vec<Weight> {
    let mut model = Vec::new();
    for layer in 0..layers {
        for (name, shape, turned) in [
            ("attention.query", (width, width), true),
            ("attention.key", (width, width), true),
            ("attention.value", (width, width), true),
            ("attention.output", (width, width), true),
            ("mlp.widen", (4 * width, width), false),
            ("mlp.narrow", (width, 4 * width), false),
        ] {
            model.push(Weight {
                name: format!("layers.{layer}.{name}"),
                values: random_matrix(shape, 200000, 1048576.0, rng),
                turned,
            });
        }
    }
    model
}

/// Makes factors for the weights whose name ends in one of `targets`.
fn make_adapter(
    model: &[Weight],
    targets: &[&str],
    rank: usize,
    alpha: f32,
    rng: &mut Rng,
) -> Adapter {
    let mut factors = Vec::new();
    for (i, weight) in model.iter().enumerate() {
        if !targets.iter().any(|target| weight.name.ends_with(target)) {
            continue;
        }
        let (rows, columns) = weight.values.dim();
        let (inputs, outputs) = if weight.turned {
            (rows, columns)
        } else {
            (columns, rows)
        };
        factors.push(Factors {
            weight: i,
            down: random_matrix((rank, inputs), 24, 256.0, rng),
            up: random_matrix((outputs, rank), 24, 256.0, rng),
        });
    }
    Adapter {
        rank,
        alpha,
        factors,
    }
}

/// Adds the adapter to the model and returns the sum of the squared changes.
fn merge(model: &mut [Weight], adapter: &Adapter) -> f64 {
    let scale = adapter.alpha / adapter.rank as f32;
    let mut total = 0.0;
    for factors in &adapter.factors {
        let mut change = factors.up.dot(&factors.down) * scale;
        let weight = &mut model[factors.weight];
        if weight.turned {
            change = change.reversed_axes();
        }
        weight.values += &change;
        total += change.iter().map(|&c| c as f64 * c as f64).sum::<f64>();
    }
    total
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let layers: usize = args[1].parse().unwrap();
    let width: usize = args[2].parse().unwrap();
    let mut rng = Rng { state: 319 };
    let mut model = make_model(layers, width, &mut rng);
    let all = ["query", "key", "value", "output", "widen", "narrow"];
    let adapters = [
        make_adapter(&model, &["query", "value"], 8, 16.0, &mut rng),
        make_adapter(&model, &all, 16, 8.0, &mut rng),
        make_adapter(&model, &["widen", "narrow"], 32, 32.0, &mut rng),
    ];

    let started = Instant::now();
    let changes: Vec<String> = adapters
        .iter()
        .map(|adapter| format!("{:.3}", merge(&mut model, adapter).sqrt()))
        .collect();
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let mut parameters = 0;
    let mut checksum = 0;
    for weight in &model {
        parameters += weight.values.len();
        for value in &weight.values {
            let units = (value * 1048576.0) as i64;
            checksum = (checksum * 31 + units + 1000000007) % 1000000007;
        }
    }
    println!(
        "lora_merge weights={} parameters={parameters} changes={} checksum={checksum}",
        model.len(),
        changes.join(",")
    );
}

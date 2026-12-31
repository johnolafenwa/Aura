//! Merges LoRA adapters into the weights of a small transformer, so that the model runs
//! without them.
//!
//! The gemm crate adds each product straight to the weight, with AVX-512 where the CPU has
//! it. The size of the change comes from the thin matrices alone, so the change is never
//! stored.
use std::time::Instant;

struct Rng {
    state: u64,
}

impl Rng {
    fn next(&mut self) -> u64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Matrix {
    rows: usize,
    columns: usize,
    values: Vec<f32>,
}

impl Matrix {
    /// Whole numbers from -limit to limit, divided by `unit`. An f32 holds them exactly.
    fn random((rows, columns): (usize, usize), limit: i32, unit: f32, rng: &mut Rng) -> Matrix {
        let values = (0..rows * columns)
            .map(|_| (rng.next() as i32 % (2 * limit + 1) - limit) as f32 / unit)
            .collect();
        Matrix {
            rows,
            columns,
            values,
        }
    }
}

struct Weight {
    name: String,
    /// Inputs by outputs when turned, and outputs by inputs otherwise.
    values: Matrix,
    turned: bool,
}

struct Factors {
    /// The place of the weight in the model.
    weight: usize,
    /// Rank by inputs.
    down: Matrix,
    /// Outputs by rank.
    up: Matrix,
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
                values: Matrix::random(shape, 200000, 1048576.0, rng),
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
        let (mut inputs, mut outputs) = (weight.values.columns, weight.values.rows);
        if weight.turned {
            std::mem::swap(&mut inputs, &mut outputs);
        }
        factors.push(Factors {
            weight: i,
            down: Matrix::random((rank, inputs), 24, 256.0, rng),
            up: Matrix::random((outputs, rank), 24, 256.0, rng),
        });
    }
    Adapter {
        rank,
        alpha,
        factors,
    }
}

/// Adds `scale` times `left` times `right` to `result`. The steps are the distance between
/// neighbours in a column and in a row.
fn add_product(
    result: (&mut [f32], [usize; 2]),
    (left, left_steps): (&[f32], [usize; 2]),
    (right, right_steps): (&[f32], [usize; 2]),
    [rows, inner, columns]: [usize; 3],
    scale: f32,
) {
    let (result, steps) = result;
    let last = |steps: [usize; 2], rows, columns| steps[0] * (rows - 1) + steps[1] * (columns - 1);
    assert!(last(steps, rows, columns) < result.len());
    assert!(last(left_steps, rows, inner) < left.len());
    assert!(last(right_steps, inner, columns) < right.len());
    // SAFETY: the last element of each matrix is inside its slice, as checked above.
    unsafe {
        gemm::gemm(
            rows,
            columns,
            inner,
            result.as_mut_ptr(),
            steps[1] as isize,
            steps[0] as isize,
            true,
            left.as_ptr(),
            left_steps[1] as isize,
            left_steps[0] as isize,
            right.as_ptr(),
            right_steps[1] as isize,
            right_steps[0] as isize,
            1.0,
            scale,
            false,
            false,
            false,
            gemm::Parallelism::None,
        );
    }
}

/// Adds the adapter to the model and returns the sum of the squared changes.
fn merge(model: &mut [Weight], adapter: &Adapter) -> f64 {
    let rank = adapter.rank;
    let scale = adapter.alpha / rank as f32;
    let mut total = 0.0;
    for Factors { weight, down, up } in &adapter.factors {
        let weight = &mut model[*weight];
        let columns = weight.values.columns;
        let steps = if weight.turned {
            [1, columns]
        } else {
            [columns, 1]
        };
        let rows_first = |m: &Matrix| [m.columns, 1];
        let turned = |m: &Matrix| [1, m.columns];
        let up_rows = (&up.values[..], rows_first(up));
        let down_rows = (&down.values[..], rows_first(down));
        let values = (&mut weight.values.values[..], steps);
        add_product(
            values,
            up_rows,
            down_rows,
            [up.rows, rank, down.columns],
            scale,
        );

        // The sum of the squares of a product is the sum over the products of each factor
        // with itself, multiplied number by number.
        let mut up_square = vec![0.0; rank * rank];
        let mut down_square = vec![0.0; rank * rank];
        let up_turned = (&up.values[..], turned(up));
        let down_turned = (&down.values[..], turned(down));
        let sizes = [rank, up.rows, rank];
        add_product((&mut up_square, [rank, 1]), up_turned, up_rows, sizes, 1.0);
        let sizes = [rank, down.columns, rank];
        add_product(
            (&mut down_square, [rank, 1]),
            down_rows,
            down_turned,
            sizes,
            1.0,
        );
        let pairs = up_square.iter().zip(&down_square);
        let sum: f64 = pairs.map(|(a, b)| *a as f64 * *b as f64).sum();
        total += sum * scale as f64 * scale as f64;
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
        parameters += weight.values.values.len();
        for value in &weight.values.values {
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

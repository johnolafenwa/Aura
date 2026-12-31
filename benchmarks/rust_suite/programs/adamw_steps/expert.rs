//! Updates a transformer's worth of parameter lists with AdamW, as training does after
//! each batch: clip the slopes, follow a warm-up schedule, decay the weights, take a step.
//!
//! The four numbers that belong to a weight are kept together in blocks of sixteen. The
//! first pass only finds the size of the slopes, and the second works them out again.
use multiversion::multiversion;
use std::time::Instant;

const LANES: usize = 16;

type Lanes = [f32; LANES];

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

#[derive(Clone, Copy)]
struct Block {
    values: Lanes,
    targets: Lanes,
    means: Lanes,
    squares: Lanes,
}

struct Parameter {
    /// The unused places of the last block have a distance of zero for good.
    blocks: Vec<Block>,
    size: usize,
    decays: bool,
    steepness: f32,
}

impl Parameter {
    fn new(size: usize, decays: bool, rng: &mut Rng) -> Parameter {
        let empty = [0.0; LANES];
        let block = Block {
            values: empty,
            targets: empty,
            means: empty,
            squares: empty,
        };
        let mut blocks = vec![block; size.div_ceil(LANES)];
        for i in 0..size {
            blocks[i / LANES].values[i % LANES] = (rng.unit() - 0.5) as f32;
        }
        for i in 0..size {
            blocks[i / LANES].targets[i % LANES] = (rng.unit() * 2.0 - 1.0) as f32;
        }
        Parameter {
            blocks,
            size,
            decays,
            steepness: (0.01 + rng.unit() * 0.2) as f32,
        }
    }
}

/// The sum of the squared distances.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn distance_square(blocks: &[Block]) -> f64 {
    let mut total = 0.0;
    for blocks in blocks.chunks(64) {
        let mut sums = [0.0f32; LANES];
        for block in blocks {
            for lane in 0..LANES {
                let distance = block.values[lane] - block.targets[lane];
                sums[lane] += distance * distance;
            }
        }
        total += sums.iter().sum::<f32>() as f64;
    }
    total
}

struct Rates {
    kept: f32,
    reach: f32,
    spread: f32,
}

#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn step(blocks: &mut [Block], scale: f32, rates: &Rates) {
    let (mean_share, square_share, kept_square) = (0.1f32, (1.0 - 0.999f64) as f32, 0.999f32);
    for block in blocks {
        for lane in 0..LANES {
            let slope = scale * (block.values[lane] - block.targets[lane]);
            let mean = block.means[lane] + mean_share * (slope - block.means[lane]);
            let square = kept_square * block.squares[lane] + square_share * slope * slope;
            block.means[lane] = mean;
            block.squares[lane] = square;
            let size = square.sqrt() * rates.spread + 0.00000001;
            block.values[lane] = block.values[lane] * rates.kept - rates.reach * mean / size;
        }
    }
}

fn speed_at(step: usize, steps: usize) -> f64 {
    let warm_up = (steps / 10).max(1);
    if step <= warm_up {
        return 0.02 * step as f64 / warm_up as f64;
    }
    let done = (step - warm_up) as f64 / (steps - warm_up) as f64;
    0.01 * (1.0 + (std::f64::consts::PI * done).cos()) + 0.0002
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (width, layers, steps) = (args[0], args[1], args[2]);
    let mut rng = Rng { state: 20011 };
    let square = width * width;
    let mut parameters = vec![Parameter::new(200 * width, true, &mut rng)];
    for _ in 0..layers {
        for matrix in [square, square, square, square, 4 * square, 4 * square] {
            parameters.push(Parameter::new(matrix, true, &mut rng));
            // The first of the two large matrices has four times as many biases.
            let wide = parameters.len() % 12 == 10;
            let bias = if wide { 4 * width } else { width };
            parameters.push(Parameter::new(bias, false, &mut rng));
        }
    }
    let started = Instant::now();
    let (mut first_loss, mut loss, mut clipped) = (0.0, 0.0, 0);
    for count in 1..=steps {
        loss = 0.0;
        let mut square = 0.0;
        for parameter in &parameters {
            let steepness = parameter.steepness as f64;
            let distance = distance_square(&parameter.blocks);
            loss += 0.5 * steepness * distance;
            square += steepness * steepness * distance;
        }
        if count == 1 {
            first_loss = loss;
        }
        let factor = 1.0 / (square.sqrt() + 0.000001);
        clipped += (factor < 1.0) as usize;
        let speed = speed_at(count, steps);
        for parameter in &mut parameters {
            let rates = Rates {
                kept: (1.0 - if parameter.decays { speed * 0.01 } else { 0.0 }) as f32,
                reach: (speed / (1.0 - 0.9f64.powi(count as i32))) as f32,
                spread: (1.0 / (1.0 - 0.999f64.powi(count as i32)).sqrt()) as f32,
            };
            let scale = (parameter.steepness as f64 * factor.min(1.0)) as f32;
            step(&mut parameter.blocks, scale, &rates);
        }
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let numbers: usize = parameters.iter().map(|parameter| parameter.size).sum();
    let values = parameters.iter().flat_map(|parameter| &parameter.blocks);
    let size: f64 = values
        .flat_map(|block| block.values)
        .map(|value| value as f64 * value as f64)
        .sum();
    println!(
        "adamw_steps lists={} numbers={numbers} steps={steps} clipped={clipped} first={first_loss:.1} last={loss:.4} size={:.6}",
        parameters.len(),
        size / numbers as f64
    );
}

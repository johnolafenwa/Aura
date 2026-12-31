//! Updates a transformer's worth of parameter lists with AdamW, as training does after
//! each batch: clip the slopes, follow a warm-up schedule, decay the weights, take a step.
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

struct Parameter {
    values: Vec<f32>,
    slopes: Vec<f32>,
    /// Running means of the slopes and of their squares.
    means: Vec<f32>,
    squares: Vec<f32>,
    /// Only matrices shrink a little each step.
    decays: bool,
    /// The best values, and how steep the way to them is.
    targets: Vec<f32>,
    steepness: f32,
}

impl Parameter {
    fn new(size: usize, decays: bool, rng: &mut Rng) -> Parameter {
        let values = (0..size).map(|_| (rng.unit() - 0.5) as f32).collect();
        let targets = (0..size).map(|_| (rng.unit() * 2.0 - 1.0) as f32).collect();
        Parameter {
            values,
            slopes: vec![0.0; size],
            means: vec![0.0; size],
            squares: vec![0.0; size],
            decays,
            targets,
            steepness: (0.01 + rng.unit() * 0.2) as f32,
        }
    }

    /// Works out the slopes of 0.5 * steepness * distance^2 and returns the loss.
    fn backward(&mut self) -> f64 {
        let mut loss = 0.0;
        let pairs = self.values.iter().zip(&self.targets);
        for (slope, (value, target)) in self.slopes.iter_mut().zip(pairs) {
            let distance = value - target;
            *slope = self.steepness * distance;
            loss += 0.5 * (*slope * distance) as f64;
        }
        loss
    }

    fn slope_square(&self) -> f64 {
        self.slopes
            .iter()
            .map(|&slope| slope as f64 * slope as f64)
            .sum()
    }

    fn scale_slopes(&mut self, factor: f32) {
        for slope in &mut self.slopes {
            *slope *= factor;
        }
    }
}

/// The lists of a transformer: a table of tokens, then for each layer the attention and
/// feed-forward matrices with their biases and norms.
fn make_parameters(width: usize, layers: usize, rng: &mut Rng) -> Vec<Parameter> {
    let mut parameters = vec![Parameter::new(200 * width, true, rng)];
    for _ in 0..layers {
        for _ in 0..4 {
            parameters.push(Parameter::new(width * width, true, rng));
            parameters.push(Parameter::new(width, false, rng));
        }
        parameters.push(Parameter::new(4 * width * width, true, rng));
        parameters.push(Parameter::new(4 * width, false, rng));
        parameters.push(Parameter::new(4 * width * width, true, rng));
        parameters.push(Parameter::new(width, false, rng));
    }
    parameters
}

struct AdamW {
    first: f64,
    second: f64,
    epsilon: f64,
    decay: f64,
}

impl AdamW {
    /// `count` is the number of this step, from 1.
    fn step(&self, parameter: &mut Parameter, speed: f64, count: i32) {
        let mean_share = (1.0 - self.first) as f32;
        let square_share = (1.0 - self.second) as f32;
        let kept_square = self.second as f32;
        // Both means start at zero, so early ones are too small.
        let reach = (speed / (1.0 - self.first.powi(count))) as f32;
        let spread = (1.0 / (1.0 - self.second.powi(count)).sqrt()) as f32;
        let epsilon = self.epsilon as f32;
        let kept = if parameter.decays {
            (1.0 - speed * self.decay) as f32
        } else {
            1.0
        };
        for i in 0..parameter.values.len() {
            let slope = parameter.slopes[i];
            let mean = parameter.means[i] + mean_share * (slope - parameter.means[i]);
            let square = kept_square * parameter.squares[i] + square_share * slope * slope;
            parameter.means[i] = mean;
            parameter.squares[i] = square;
            let size = square.sqrt() * spread + epsilon;
            parameter.values[i] = parameter.values[i] * kept - reach * mean / size;
        }
    }
}

/// Rises in a line, then falls along half a cosine.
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
    let mut parameters = make_parameters(width, layers, &mut rng);
    let optimizer = AdamW {
        first: 0.9,
        second: 0.999,
        epsilon: 0.00000001,
        decay: 0.01,
    };
    let started = Instant::now();
    let (mut first_loss, mut loss, mut clipped) = (0.0, 0.0, 0);
    for step in 1..=steps {
        loss = 0.0;
        let mut square = 0.0;
        for parameter in &mut parameters {
            loss += parameter.backward();
            square += parameter.slope_square();
        }
        if step == 1 {
            first_loss = loss;
        }
        let factor = 1.0 / (square.sqrt() + 0.000001);
        if factor < 1.0 {
            clipped += 1;
            for parameter in &mut parameters {
                parameter.scale_slopes(factor as f32);
            }
        }
        for parameter in &mut parameters {
            optimizer.step(parameter, speed_at(step, steps), step as i32);
        }
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let values = parameters.iter().flat_map(|parameter| &parameter.values);
    let count: usize = parameters
        .iter()
        .map(|parameter| parameter.values.len())
        .sum();
    let size: f64 = values.map(|&value| value as f64 * value as f64).sum();
    println!(
        "adamw_steps lists={} numbers={count} steps={steps} clipped={clipped} first={first_loss:.3} last={loss:.4} size={:.6}",
        parameters.len(),
        size / count as f64
    );
}

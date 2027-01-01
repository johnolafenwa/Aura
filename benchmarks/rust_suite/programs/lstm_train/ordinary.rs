//! Trains an LSTM to add up the two marked numbers of a sequence, by walking forwards and
//! then backwards through time.
use ndarray::{concatenate, s, Array2, Axis, Zip};
use std::time::Instant;

const INPUTS: usize = 2;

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

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

/// What one moment leaves behind for the way back.
struct Moment<'a> {
    x: &'a Array2<f32>,
    hidden: Array2<f32>,
    cell: Array2<f32>,
    enter: Array2<f32>,
    keep: Array2<f32>,
    content: Array2<f32>,
    show: Array2<f32>,
    /// tanh of the new cell.
    shown: Array2<f32>,
}

struct Slopes {
    from_input: Array2<f32>,
    from_hidden: Array2<f32>,
    bias: Array2<f32>,
    answer: Array2<f32>,
    answer_bias: f32,
}

/// The columns of the weights are in four parts, one for each gate: input, forget, new
/// content and output.
struct Lstm {
    size: usize,
    from_input: Array2<f32>,
    from_hidden: Array2<f32>,
    bias: Array2<f32>,
    answer: Array2<f32>,
    answer_bias: f32,
}

impl Lstm {
    /// Runs every moment and returns what they left behind, and the last hidden values.
    fn forward<'a>(&self, moments: &'a [Array2<f32>]) -> (Vec<Moment<'a>>, Array2<f32>) {
        let size = self.size;
        let mut hidden = Array2::zeros((moments[0].nrows(), size));
        let mut cell = hidden.clone();
        let mut passed = Vec::with_capacity(moments.len());
        for x in moments {
            let raw = x.dot(&self.from_input) + hidden.dot(&self.from_hidden) + &self.bias;
            let gate = |place: usize| raw.slice(s![.., place * size..(place + 1) * size]);
            let enter = gate(0).mapv(sigmoid);
            let keep = gate(1).mapv(sigmoid);
            let content = gate(2).mapv(f32::tanh);
            let show = gate(3).mapv(sigmoid);
            let next_cell = &keep * &cell + &enter * &content;
            let shown = next_cell.mapv(f32::tanh);
            let next_hidden = &show * &shown;
            passed.push(Moment {
                x,
                hidden,
                cell,
                enter,
                keep,
                content,
                show,
                shown,
            });
            hidden = next_hidden;
            cell = next_cell;
        }
        (passed, hidden)
    }

    /// Sums the slopes of every moment, from the last to the first.
    fn backward(&self, passed: &[Moment], last: &Array2<f32>, errors: &Array2<f32>) -> Slopes {
        let mut from_input = Array2::zeros(self.from_input.dim());
        let mut from_hidden = Array2::zeros(self.from_hidden.dim());
        let mut bias = Array2::zeros(self.bias.dim());
        let mut d_hidden = errors.dot(&self.answer.t());
        let mut d_cell = Array2::<f32>::zeros(last.dim());
        for moment in passed.iter().rev() {
            let mut through = &moment.show * &d_hidden;
            Zip::from(&mut through)
                .and(&moment.shown)
                .and(&d_cell)
                .for_each(|value, shown, below| *value = *value * (1.0 - shown * shown) + below);
            let open = |gate: &Array2<f32>| gate.mapv(|gate| gate * (1.0 - gate));
            let raw = concatenate![
                Axis(1),
                &through * &moment.content * open(&moment.enter),
                &through * &moment.cell * open(&moment.keep),
                &through * &moment.enter * moment.content.mapv(|content| 1.0 - content * content),
                &d_hidden * &moment.shown * open(&moment.show)
            ];
            d_cell = through * &moment.keep;
            from_input += &moment.x.t().dot(&raw);
            from_hidden += &moment.hidden.t().dot(&raw);
            bias += &raw.sum_axis(Axis(0));
            d_hidden = raw.dot(&self.from_hidden.t());
        }
        Slopes {
            from_input,
            from_hidden,
            bias,
            answer: last.t().dot(errors),
            answer_bias: errors.sum(),
        }
    }

    /// Moves the weights down the slopes. Slopes longer than 1 together are cut to 1.
    fn learn(&mut self, slopes: &Slopes, speed: f64) {
        let square = square_sum(&slopes.from_input)
            + square_sum(&slopes.from_hidden)
            + square_sum(&slopes.bias)
            + square_sum(&slopes.answer)
            + (slopes.answer_bias * slopes.answer_bias) as f64;
        let step = (speed * (1.0 / (square.sqrt() + 0.000001)).min(1.0)) as f32;
        self.from_input.scaled_add(-step, &slopes.from_input);
        self.from_hidden.scaled_add(-step, &slopes.from_hidden);
        self.bias.scaled_add(-step, &slopes.bias);
        self.answer.scaled_add(-step, &slopes.answer);
        self.answer_bias -= slopes.answer_bias * step;
    }
}

fn square_sum(x: &Array2<f32>) -> f64 {
    x.iter().map(|value| (value * value) as f64).sum()
}

struct Batch {
    /// One [row, 2] matrix of a number and its mark for each moment.
    moments: Vec<Array2<f32>>,
    answers: Vec<f32>,
}

/// One number in each half of a sequence is marked.
fn make_batch(rows: usize, length: usize, rng: &mut Rng) -> Batch {
    let mut moments = vec![Array2::zeros((rows, INPUTS)); length];
    let mut answers = Vec::with_capacity(rows);
    for row in 0..rows {
        let first = rng.next() as usize % (length / 2);
        let second = length / 2 + rng.next() as usize % (length / 2);
        let mut answer = 0.0;
        for (place, moment) in moments.iter_mut().enumerate() {
            let value = (rng.unit() - 0.5) as f32;
            moment[[row, 0]] = value;
            if place == first || place == second {
                moment[[row, 1]] = 1.0;
                answer += value;
            }
        }
        answers.push(answer);
    }
    Batch { moments, answers }
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (size, length, rows, steps) = (args[0], args[1], args[2], args[3]);
    let mut rng = Rng { state: 22013 };
    let scale = 2.0 / (size as f64).sqrt();
    let mut model = Lstm {
        size,
        from_input: random_matrix(INPUTS, 4 * size, 1.0, &mut rng),
        from_hidden: random_matrix(size, 4 * size, scale, &mut rng),
        bias: Array2::zeros((1, 4 * size)),
        answer: random_matrix(size, 1, scale, &mut rng),
        answer_bias: 0.0,
    };
    // A cell keeps most of its value at first.
    model.bias.slice_mut(s![.., size..2 * size]).fill(1.0);
    let batches: Vec<Batch> = (0..8).map(|_| make_batch(rows, length, &mut rng)).collect();
    let started = Instant::now();
    let mut losses = Vec::with_capacity(steps);
    for step in 0..steps {
        let batch = &batches[step % batches.len()];
        let (passed, last) = model.forward(&batch.moments);
        let mut errors = last.dot(&model.answer) + model.answer_bias;
        let mut loss = 0.0;
        for (error, answer) in errors.iter_mut().zip(&batch.answers) {
            *error -= answer;
            loss += (*error * *error) as f64;
            *error *= 2.0 / rows as f32;
        }
        losses.push(loss / rows as f64);
        let slopes = model.backward(&passed, &last, &errors);
        model.learn(&slopes, 0.3);
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let weight =
        square_sum(&model.from_input) + square_sum(&model.from_hidden) + square_sum(&model.answer);
    println!(
        "lstm_train size={size} length={length} rows={rows} steps={steps} first={:.5} last={:.5} mean={:.5} weight={weight:.3}",
        losses[0],
        losses[steps - 1],
        losses.iter().sum::<f64>() / steps as f64
    );
}

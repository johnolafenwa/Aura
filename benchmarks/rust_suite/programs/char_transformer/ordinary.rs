//! Trains a transformer with one block to guess the next letter of a text. The slopes of
//! every step are written out by hand.
use ndarray::{s, Array2, ArrayView2, Axis, Slice};
use std::time::Instant;

const LETTERS: usize = 27;
const LENGTH: usize = 32;
const HEADS: usize = 4;
const SPEED: f32 = 0.2;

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

/// A text of made-up words. Letter 0 is the space.
fn make_text(count: usize, rng: &mut Rng) -> Vec<usize> {
    let words: Vec<Vec<usize>> = (0..60)
        .map(|_| {
            let size = 2 + rng.next() % 5;
            (0..size).map(|_| 1 + rng.next() as usize % 26).collect()
        })
        .collect();
    let mut text = Vec::new();
    while text.len() < count {
        let number = rng.next();
        text.extend(&words[(number % (1 + rng.next() % 60)) as usize]);
        text.push(0);
    }
    text
}

struct Normal {
    values: Array2<f32>,
    spread: Array2<f32>,
}

impl Normal {
    /// Gives every row a mean of 0 and a spread of 1.
    fn new(x: &Array2<f32>) -> Normal {
        let centered = x - &x.mean_axis(Axis(1)).unwrap().insert_axis(Axis(1));
        let variance = (&centered * &centered).mean_axis(Axis(1)).unwrap();
        let spread = (variance + 0.00001).sqrt().insert_axis(Axis(1));
        Normal {
            values: centered / &spread,
            spread,
        }
    }

    fn back(&self, slope: &Array2<f32>) -> Array2<f32> {
        let mean = slope.mean_axis(Axis(1)).unwrap().insert_axis(Axis(1));
        let along = (slope * &self.values).mean_axis(Axis(1)).unwrap();
        (slope - &mean - &self.values * &along.insert_axis(Axis(1))) / &self.spread
    }
}

fn softmax(scores: &mut Array2<f32>) {
    for mut row in scores.rows_mut() {
        let largest = row.fold(f32::NEG_INFINITY, |a, &b| a.max(b));
        row.mapv_inplace(|score| (score - largest).exp());
        let total = row.sum();
        row /= total;
    }
}

/// weight -= SPEED * inputs turned * slope
fn learn(weight: &mut Array2<f32>, inputs: &Array2<f32>, slope: &Array2<f32>) {
    weight.scaled_add(-SPEED, &inputs.t().dot(slope));
}

struct Transformer {
    letters: Array2<f32>,
    places: Array2<f32>,
    query: Array2<f32>,
    key: Array2<f32>,
    value: Array2<f32>,
    output: Array2<f32>,
    widen: Array2<f32>,
    bias: Array2<f32>,
    narrow: Array2<f32>,
    scores: Array2<f32>,
}

/// Calls `run` for each head of each text with the part of a [token, width] matrix that
/// belongs to it.
fn each_head(texts: usize, width: usize, mut run: impl FnMut(usize, [Slice; 2])) {
    let size = width / HEADS;
    for text in 0..texts {
        for head in 0..HEADS {
            let rows = Slice::from(text * LENGTH..(text + 1) * LENGTH);
            let columns = Slice::from(head * size..(head + 1) * size);
            run(text * HEADS + head, [rows, columns]);
        }
    }
}

fn part(x: &Array2<f32>, [rows, columns]: [Slice; 2]) -> ArrayView2<'_, f32> {
    x.slice(s![rows, columns])
}

impl Transformer {
    fn new(width: usize, rng: &mut Rng) -> Transformer {
        let scale = 3.4 / (width as f64).sqrt();
        Transformer {
            letters: random_matrix(LETTERS, width, 2.0, rng),
            places: random_matrix(LENGTH, width, 1.0, rng),
            query: random_matrix(width, width, scale, rng),
            key: random_matrix(width, width, scale, rng),
            value: random_matrix(width, width, scale, rng),
            output: random_matrix(width, width, scale, rng),
            widen: random_matrix(width, 4 * width, scale, rng),
            bias: Array2::zeros((1, 4 * width)),
            narrow: random_matrix(4 * width, width, 0.5 * scale, rng),
            scores: random_matrix(width, LETTERS, scale, rng),
        }
    }

    /// One step of training on a batch of letters. Returns the mean loss.
    fn train(&mut self, inputs: &[usize], targets: &[usize]) -> f64 {
        let rows = inputs.len();
        let width = self.letters.ncols();
        let mut x0 = Array2::zeros((rows, width));
        for (row, mut x) in x0.rows_mut().into_iter().enumerate() {
            x += &self.letters.row(inputs[row]);
            x += &self.places.row(row % LENGTH);
        }
        let n1 = Normal::new(&x0);
        let q = n1.values.dot(&self.query);
        let k = n1.values.dot(&self.key);
        let v = n1.values.dot(&self.value);
        let scale = 1.0 / ((width / HEADS) as f32).sqrt();
        let mut attention: Vec<Array2<f32>> = Vec::new();
        let mut mixed = Array2::zeros((rows, width));
        each_head(rows / LENGTH, width, |_, place| {
            let mut weights = part(&q, place).dot(&part(&k, place).t()) * scale;
            for ((row, column), weight) in weights.indexed_iter_mut() {
                if column > row {
                    *weight = f32::NEG_INFINITY;
                }
            }
            softmax(&mut weights);
            let [rows, columns] = place;
            mixed
                .slice_mut(s![rows, columns])
                .assign(&weights.dot(&part(&v, place)));
            attention.push(weights);
        });
        let x1 = &x0 + mixed.dot(&self.output);
        let n2 = Normal::new(&x1);
        let hidden = (n2.values.dot(&self.widen) + &self.bias).mapv(|value| value.max(0.0));
        let x2 = &x1 + hidden.dot(&self.narrow);
        let n3 = Normal::new(&x2);
        let mut chances = n3.values.dot(&self.scores);
        softmax(&mut chances);

        let mut loss = 0.0;
        let mut d_scores = chances;
        for (row, &target) in targets.iter().enumerate() {
            loss -= (d_scores[[row, target]] as f64).ln();
            d_scores[[row, target]] -= 1.0;
        }
        d_scores /= rows as f32;
        let d_x2 = n3.back(&d_scores.dot(&self.scores.t()));
        let mut d_hidden = d_x2.dot(&self.narrow.t());
        d_hidden.zip_mut_with(&hidden, |slope, &value| {
            if value <= 0.0 {
                *slope = 0.0;
            }
        });
        let d_x1 = &d_x2 + n2.back(&d_hidden.dot(&self.widen.t()));
        let d_mixed = d_x1.dot(&self.output.t());
        let mut d_q = Array2::zeros((rows, width));
        let mut d_k = Array2::zeros((rows, width));
        let mut d_v = Array2::zeros((rows, width));
        each_head(rows / LENGTH, width, |number, place| {
            let weights = &attention[number];
            let d_mixed = part(&d_mixed, place);
            let mut d_weights = d_mixed.dot(&part(&v, place).t());
            for (mut slopes, weights) in d_weights.rows_mut().into_iter().zip(weights.rows()) {
                let average = slopes.dot(&weights);
                slopes.zip_mut_with(&weights, |slope, &weight| {
                    *slope = weight * (*slope - average) * scale;
                });
            }
            let [rows, columns] = place;
            let place = s![rows, columns];
            d_v.slice_mut(place).assign(&weights.t().dot(&d_mixed));
            d_q.slice_mut(place).assign(&d_weights.dot(&k.slice(place)));
            d_k.slice_mut(place)
                .assign(&d_weights.t().dot(&q.slice(place)));
        });
        let d_n1 = d_q.dot(&self.query.t()) + d_k.dot(&self.key.t()) + d_v.dot(&self.value.t());
        let d_x0 = &d_x1 + n1.back(&d_n1);

        learn(&mut self.scores, &n3.values, &d_scores);
        learn(&mut self.narrow, &hidden, &d_x2);
        learn(&mut self.widen, &n2.values, &d_hidden);
        let d_bias = d_hidden.sum_axis(Axis(0)).insert_axis(Axis(0));
        self.bias.scaled_add(-SPEED, &d_bias);
        learn(&mut self.output, &mixed, &d_x1);
        learn(&mut self.query, &n1.values, &d_q);
        learn(&mut self.key, &n1.values, &d_k);
        learn(&mut self.value, &n1.values, &d_v);
        for (row, slope) in d_x0.rows().into_iter().enumerate() {
            self.letters.row_mut(inputs[row]).scaled_add(-SPEED, &slope);
            self.places.row_mut(row % LENGTH).scaled_add(-SPEED, &slope);
        }
        loss / rows as f64
    }

    fn size(&self) -> f64 {
        [
            &self.letters,
            &self.places,
            &self.query,
            &self.key,
            &self.value,
            &self.output,
            &self.widen,
            &self.bias,
            &self.narrow,
            &self.scores,
        ]
        .into_iter()
        .flatten()
        .map(|value| (value * value) as f64)
        .sum()
    }
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (width, batch, steps) = (args[0], args[1], args[2]);
    let mut rng = Rng { state: 21013 };
    let text = make_text(20000, &mut rng);
    let mut model = Transformer::new(width, &mut rng);
    let started = Instant::now();
    let mut losses = Vec::new();
    for _ in 0..steps {
        let mut inputs = Vec::new();
        let mut targets = Vec::new();
        for _ in 0..batch {
            let start = rng.next() as usize % (20000 - LENGTH - 1);
            inputs.extend(&text[start..start + LENGTH]);
            targets.extend(&text[start + 1..start + LENGTH + 1]);
        }
        losses.push(model.train(&inputs, &targets));
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    println!(
        "char_transformer width={width} batch={batch} steps={steps} first={:.4} last={:.3} mean={:.3} size={:.1}",
        losses[0],
        losses[steps - 1],
        losses.iter().sum::<f64>() / steps as f64,
        model.size()
    );
}

// Two layers of masked multi-head self-attention over flat lists of f32.
const WIDTH: usize = 64;
const HEADS: usize = 4;
const HEAD_WIDTH: usize = 16;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Layer {
    query: Vec<f32>,
    key: Vec<f32>,
    value: Vec<f32>,
    out: Vec<f32>,
}

fn random_list(rng: &mut Rng, count: usize, scale: f32) -> Vec<f32> {
    (0..count)
        .map(|_| (rng.next() % 2001 - 1000) as f32 / 1000.0 * scale)
        .collect()
}

fn make_layer(rng: &mut Rng) -> Layer {
    let size = WIDTH * WIDTH;
    Layer {
        query: random_list(rng, size, 0.2),
        key: random_list(rng, size, 0.2),
        value: random_list(rng, size, 0.2),
        out: random_list(rng, size, 0.2),
    }
}

fn project(x: &[f32], weights: &[f32], rows: usize) -> Vec<f32> {
    let mut out = vec![0.0; rows * WIDTH];
    for row in 0..rows {
        for column in 0..WIDTH {
            let mut total = 0.0;
            for i in 0..WIDTH {
                total += x[row * WIDTH + i] * weights[column * WIDTH + i];
            }
            out[row * WIDTH + column] = total;
        }
    }
    out
}

fn softmax(scores: &mut [f32]) {
    let mut largest = scores[0];
    for &score in scores.iter() {
        if score > largest {
            largest = score;
        }
    }
    let mut total = 0.0;
    for score in scores.iter_mut() {
        *score = ((*score - largest) as f64).exp() as f32;
        total += *score;
    }
    for score in scores.iter_mut() {
        *score /= total;
    }
}

fn attend(x: &[f32], layer: &Layer, padding: &[bool]) -> Vec<f32> {
    let rows = padding.len();
    let q = project(x, &layer.query, rows);
    let k = project(x, &layer.key, rows);
    let v = project(x, &layer.value, rows);
    let mut mixed = vec![0.0; rows * WIDTH];
    let scale = 1.0 / (HEAD_WIDTH as f32).sqrt();
    for head in 0..HEADS {
        let offset = head * HEAD_WIDTH;
        for row in 0..rows {
            let mut scores = vec![-1000000000.0; rows];
            for other in 0..=row {
                if padding[other] && other != row {
                    continue;
                }
                let mut total = 0.0;
                for i in 0..HEAD_WIDTH {
                    total += q[row * WIDTH + offset + i] * k[other * WIDTH + offset + i];
                }
                scores[other] = total * scale;
            }
            softmax(&mut scores);
            for other in 0..=row {
                let weight = scores[other];
                for i in 0..HEAD_WIDTH {
                    mixed[row * WIDTH + offset + i] += weight * v[other * WIDTH + offset + i];
                }
            }
        }
    }
    project(&mixed, &layer.out, rows)
}

fn main() {
    let rows: usize = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(0);
    let mut rng = Rng { state: 31 };
    let mut x = random_list(&mut rng, rows * WIDTH, 1.0);
    let padding: Vec<bool> = (0..rows).map(|_| rng.next() % 10 == 0).collect();
    let layers = [make_layer(&mut rng), make_layer(&mut rng)];
    for layer in &layers {
        let out = attend(&x, layer, &padding);
        for (value, change) in x.iter_mut().zip(&out) {
            *value += change;
        }
    }
    let mut total = 0.0;
    let mut largest = x[0];
    for &value in &x {
        total += value as f64;
        largest = largest.max(value);
    }
    println!("masked_softmax_attention rows={rows} sum={total:.3} largest={largest:.3}");
}

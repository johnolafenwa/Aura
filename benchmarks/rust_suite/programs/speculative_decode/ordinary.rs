//! Speeds up a large language model with a small one: the small model guesses a few
//! tokens, and the large model checks all of them in one batch.
//!
//! The large model looks at the last four tokens with a hidden layer, and the small
//! model is a table for the last token. The random draws keep the exact odds of the
//! large model, as in the paper by Leviathan and others.

const VOCAB: usize = 512;
const CONTEXT: usize = 4;
const WIDTH: usize = 32;
const HIDDEN: usize = 256;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state as usize
    }

    fn unit(&mut self) -> f64 {
        self.next() as f64 / 2147483647.0
    }

    /// Evenly spread numbers around zero.
    fn matrix(&mut self, rows: usize, columns: usize, scale: f64) -> Matrix {
        let values = (0..rows * columns)
            .map(|_| (self.unit() * 2.0 - 1.0) * scale)
            .collect();
        Matrix { columns, values }
    }
}

struct Matrix {
    columns: usize,
    values: Vec<f64>,
}

impl Matrix {
    fn zeros(rows: usize, columns: usize) -> Matrix {
        let values = vec![0.0; rows * columns];
        Matrix { columns, values }
    }

    fn row(&self, row: usize) -> &[f64] {
        &self.values[row * self.columns..(row + 1) * self.columns]
    }

    fn row_mut(&mut self, row: usize) -> &mut [f64] {
        &mut self.values[row * self.columns..(row + 1) * self.columns]
    }

    fn times(&self, other: &Matrix) -> Matrix {
        let rows = self.values.len() / self.columns;
        let mut product = Matrix::zeros(rows, other.columns);
        for row in 0..rows {
            for (k, factor) in self.row(row).iter().enumerate() {
                for (sum, value) in product.row_mut(row).iter_mut().zip(other.row(k)) {
                    *sum += factor * value;
                }
            }
        }
        product
    }

    /// Turns each row of scores into chances that add up to one.
    fn softmax(mut self) -> Matrix {
        for row in self.values.chunks_exact_mut(self.columns) {
            let top = row.iter().copied().fold(f64::MIN, f64::max);
            let mut total = 0.0;
            for value in row.iter_mut() {
                *value = (*value - top).exp();
                total += *value;
            }
            for value in row {
                *value /= total;
            }
        }
        self
    }
}

struct LargeModel {
    embedding: Matrix,
    hidden: Matrix,
    output: Matrix,
    pairs: Matrix,
}

impl LargeModel {
    /// One row of chances for each position from `first` to the end.
    fn chances(&self, tokens: &[usize], first: usize) -> Matrix {
        let count = tokens.len() - first;
        let mut inputs = Matrix::zeros(count, CONTEXT * WIDTH);
        for row in 0..count {
            let (parts, _) = inputs.row_mut(row).as_chunks_mut::<WIDTH>();
            for (back, part) in parts.iter_mut().enumerate() {
                part.copy_from_slice(self.embedding.row(tokens[first + row - back]));
            }
        }
        let mut hidden = inputs.times(&self.hidden);
        for value in &mut hidden.values {
            *value = value.max(0.0);
        }
        let mut scores = hidden.times(&self.output);
        for row in 0..count {
            let pairs = self.pairs.row(tokens[first + row]);
            for (score, pair) in scores.row_mut(row).iter_mut().zip(pairs) {
                *score += pair;
            }
        }
        scores.softmax()
    }
}

/// Walks along the weights until they pass the drawn part of their total.
fn draw(weights: &[f64], part: f64) -> usize {
    let mut left = weights.iter().sum::<f64>() * part;
    weights
        .iter()
        .position(|weight| {
            left -= weight;
            left < 0.0
        })
        .unwrap_or(weights.len() - 1)
}

#[derive(Default)]
struct Counts {
    rounds: usize,
    guessed: usize,
    accepted: usize,
    /// The sum of the logarithms of the chances of all tokens.
    likelihood: f64,
}

struct Decoder {
    large: LargeModel,
    small: Matrix,
    depth: usize,
    counts: Counts,
}

impl Decoder {
    fn new(depth: usize, rng: &mut Rng) -> Decoder {
        let mut pairs = rng.matrix(VOCAB, VOCAB, 1.0);
        for value in &mut pairs.values {
            *value = *value * *value * *value * 8.0;
        }
        let small = Matrix {
            columns: VOCAB,
            values: pairs.values.clone(),
        };
        Decoder {
            large: LargeModel {
                embedding: rng.matrix(VOCAB, WIDTH, 1.0),
                hidden: rng.matrix(CONTEXT * WIDTH, HIDDEN, 0.1),
                output: rng.matrix(HIDDEN, VOCAB, 0.2),
                pairs,
            },
            small: small.softmax(),
            depth,
            counts: Counts::default(),
        }
    }

    /// Adds between one token and depth + 1 tokens.
    fn step(&mut self, tokens: &mut Vec<usize>, rng: &mut Rng) {
        let start = tokens.len();
        for _ in 0..self.depth {
            let guess = draw(self.small.row(tokens[tokens.len() - 1]), rng.unit());
            tokens.push(guess);
        }
        let chances = self.large.chances(tokens, start - 1);
        self.counts.rounds += 1;
        self.counts.guessed += self.depth;
        for i in 0..self.depth {
            let guess = tokens[start + i];
            let wanted = chances.row(i);
            let offered = self.small.row(tokens[start + i - 1]);
            if rng.unit() * offered[guess] >= wanted[guess] {
                // Draw again from what the small model left out.
                let missing: Vec<f64> = wanted
                    .iter()
                    .zip(offered)
                    .map(|(wanted, offered)| (wanted - offered).max(0.0))
                    .collect();
                let token = draw(&missing, rng.unit());
                tokens.truncate(start + i);
                tokens.push(token);
                self.counts.likelihood += wanted[token].ln();
                return;
            }
            self.counts.accepted += 1;
            self.counts.likelihood += wanted[guess].ln();
        }
        let extra = chances.row(self.depth);
        let token = draw(extra, rng.unit());
        tokens.push(token);
        self.counts.likelihood += extra[token].ln();
    }
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let [requests, length, depth] = args[..] else {
        panic!("give the requests, the tokens for each and the guesses in a round")
    };
    let mut rng = Rng { state: 6401 };
    let mut decoder = Decoder::new(depth, &mut rng);
    let mut total = 0;
    let mut checksum = 0;
    for _ in 0..requests {
        let mut tokens: Vec<usize> = (0..CONTEXT).map(|_| rng.next() % VOCAB).collect();
        while tokens.len() < CONTEXT + length {
            decoder.step(&mut tokens, &mut rng);
        }
        total += tokens.len() - CONTEXT;
        for token in &tokens {
            checksum = (checksum * 31 + token) % 1000000007;
        }
    }
    let Counts {
        rounds,
        guessed,
        accepted,
        likelihood,
    } = decoder.counts;
    println!(
        "speculative_decode requests={requests} tokens={total} rounds={rounds} guessed={guessed} accepted={accepted} likelihood={likelihood:.5} checksum={checksum}"
    );
}

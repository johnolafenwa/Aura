//! Finds the ten passages that are closest to each question by comparing the question
//! with every stored vector, as a small vector store does.
//!
//! Half of the questions may only see the passages of one customer.
use std::time::Instant;

const TOP: usize = 10;
const CUSTOMERS: i64 = 8;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }

    /// A whole number between -limit and limit.
    fn step(&mut self, limit: i64) -> i64 {
        self.next() % (2 * limit + 1) - limit
    }
}

/// Vectors of length 1, one after another, so a dot product says how alike two are.
struct Index {
    dim: usize,
    vectors: Vec<f32>,
    customers: Vec<i64>,
}

impl Index {
    /// The best rows with their scores, best first. Without a customer, all rows count.
    fn search(&self, question: &[f32], customer: Option<i64>) -> Vec<(f32, usize)> {
        let mut best: Vec<(f32, usize)> = Vec::with_capacity(TOP + 1);
        for (row, vector) in self.vectors.chunks_exact(self.dim).enumerate() {
            if customer.is_some_and(|customer| self.customers[row] != customer) {
                continue;
            }
            let score = dot(vector, question);
            if best.len() == TOP && score <= best[TOP - 1].0 {
                continue;
            }
            let place = best.partition_point(|(other, _)| *other >= score);
            best.insert(place, (score, row));
            best.truncate(TOP);
        }
        best
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// Scales whole numbers to vectors of length 1.
fn scale_rows(numbers: &[i64], dim: usize) -> Vec<f32> {
    numbers
        .chunks_exact(dim)
        .flat_map(|row| {
            let length = (row.iter().map(|x| x * x).sum::<i64>() as f64).sqrt();
            row.iter().map(move |x| (*x as f64 / length) as f32)
        })
        .collect()
}

fn main() {
    let mut args = std::env::args().skip(1).map(|arg| arg.parse().unwrap());
    let count: usize = args.next().unwrap();
    let dim: usize = args.next().unwrap();
    let question_count: usize = args.next().unwrap();
    let mut rng = Rng { state: 8101 };
    let passages: Vec<i64> = (0..count * dim).map(|_| rng.step(1000)).collect();
    let customers: Vec<i64> = (0..count).map(|_| rng.next() % CUSTOMERS).collect();
    // Each question is a passage with changes.
    let mut sources = Vec::new();
    let mut numbers = Vec::new();
    for _ in 0..question_count {
        let source = rng.next() as usize % count;
        sources.push(source);
        let passage = &passages[source * dim..][..dim];
        numbers.extend(passage.iter().map(|x| x + rng.step(2500)));
    }

    let started = Instant::now();
    let index = Index {
        dim,
        vectors: scale_rows(&passages, dim),
        customers,
    };
    let questions = scale_rows(&numbers, dim);
    let mut found = 0;
    let mut sum = 0.0;
    let mut checksum = 0;
    for (i, question) in questions.chunks_exact(dim).enumerate() {
        let customer = (i % 2 == 1).then(|| index.customers[sources[i]]);
        let best = index.search(question, customer);
        found += usize::from(best[0].1 == sources[i]);
        for (score, row) in best {
            sum += score as f64;
            checksum = (checksum * 31 + row) % 1000000007;
        }
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    println!(
        "flat_search vectors={count} dim={dim} questions={question_count} found={found} sum={sum:.3} checksum={checksum}"
    );
}

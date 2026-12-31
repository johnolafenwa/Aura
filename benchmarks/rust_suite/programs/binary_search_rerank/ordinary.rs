//! Searches vectors in two steps, as large vector stores do to save memory: first by one
//! bit for each number, then in full for the best hundred.
//!
//! The numbers are whole, as in vectors stored with 8 bits, so all sums are exact.
use std::time::Instant;

const TOP: usize = 10;
const SHORTLIST: usize = 100;
const TOPICS: usize = 200;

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

struct Index {
    dim: usize,
    vectors: Vec<f32>,
    /// A bit is 1 when the number is above zero. Each vector starts a new word.
    bits: Vec<u64>,
}

impl Index {
    /// The vectors with the fewest different bits, best first.
    fn shortlist(&self, bits: &[u64]) -> Vec<(u32, usize)> {
        let mut best = Vec::with_capacity(SHORTLIST + 1);
        for (id, own) in self.bits.chunks_exact(bits.len()).enumerate() {
            let different = own
                .iter()
                .zip(bits)
                .map(|(a, b)| (a ^ b).count_ones())
                .sum();
            offer(&mut best, SHORTLIST, (different, id));
        }
        best
    }

    /// Compares a question in full with some of the vectors.
    fn compare(&self, ids: impl Iterator<Item = usize>, question: &[f32]) -> Vec<(u32, usize)> {
        let mut best = Vec::with_capacity(TOP + 1);
        for id in ids {
            let vector = &self.vectors[id * self.dim..][..self.dim];
            offer(&mut best, TOP, (distance(vector, question), id));
        }
        best
    }
}

/// Keeps the smallest pairs of distance and id in order.
fn offer(best: &mut Vec<(u32, usize)>, limit: usize, pair: (u32, usize)) {
    if best.len() == limit && pair >= best[limit - 1] {
        return;
    }
    let place = best.partition_point(|other| *other <= pair);
    best.insert(place, pair);
    best.truncate(limit);
}

/// The squared distance between two vectors.
fn distance(a: &[f32], b: &[f32]) -> u32 {
    let total: f32 = a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum();
    total as u32
}

fn pack_bits(vector: &[f32]) -> impl Iterator<Item = u64> + '_ {
    vector.chunks(64).map(|part| {
        let bits = part.iter().enumerate();
        bits.fold(0, |word, (i, value)| word | u64::from(*value > 0.0) << i)
    })
}

/// Vectors that lie around some topics.
fn make_vectors(count: usize, dim: usize, topics: &[i64], rng: &mut Rng) -> Vec<f32> {
    let mut values = Vec::with_capacity(count * dim);
    for _ in 0..count {
        let topic = rng.next() as usize % TOPICS;
        let center = &topics[topic * dim..][..dim];
        values.extend(center.iter().map(|value| (value + rng.step(45)) as f32));
    }
    values
}

fn main() {
    let mut args = std::env::args().skip(1).map(|arg| arg.parse().unwrap());
    let count: usize = args.next().unwrap();
    let dim: usize = args.next().unwrap();
    let question_count: usize = args.next().unwrap();
    let mut rng = Rng { state: 8601 };
    let topics: Vec<i64> = (0..TOPICS * dim).map(|_| rng.step(60)).collect();
    let vectors = make_vectors(count, dim, &topics, &mut rng);
    let questions = make_vectors(question_count, dim, &topics, &mut rng);

    let started = Instant::now();
    let bits = vectors.chunks_exact(dim).flat_map(pack_bits).collect();
    let index = Index { dim, vectors, bits };
    let mut found = 0;
    let mut different = 0;
    let mut sum = 0;
    let mut checksum = 0;
    for (row, question) in questions.chunks_exact(dim).enumerate() {
        let bits: Vec<u64> = pack_bits(question).collect();
        let shortlist = index.shortlist(&bits);
        different += shortlist.iter().map(|pair| pair.0 as u64).sum::<u64>();
        let best = index.compare(shortlist.iter().map(|pair| pair.1), question);
        for (far, id) in &best {
            sum += *far as u64;
            checksum = (checksum * 31 + id) % 1000000007;
        }
        if row.is_multiple_of(10) {
            let exact = index.compare(0..count, question);
            found += exact.iter().filter(|pair| best.contains(pair)).count();
        }
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let recall = found as f64 / (question_count.div_ceil(10) * TOP) as f64;
    println!(
        "binary_search_rerank vectors={count} dim={dim} questions={question_count} recall={recall:.4} different={different} sum={sum} checksum={checksum}"
    );
}

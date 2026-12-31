//! Finds the closest vectors without a look at all of them: the vectors are sorted into
//! groups, and a question only reads the few groups whose centers are closest.
//!
//! Every tenth question is also compared with all vectors, to measure how many of the
//! true answers were found. The numbers are whole, as in vectors stored with 8 bits, so
//! all sums are exact.
const TOP: usize = 10;
const ROUNDS: usize = 6;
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

#[derive(Clone, Default)]
struct Group {
    rows: Vec<usize>,
    /// The vectors of these rows, one after another.
    vectors: Vec<f32>,
}

struct Index {
    centers: Vec<f32>,
    groups: Vec<Group>,
}

impl Index {
    /// The closest rows with their distances, best first.
    fn search(&self, question: &[f32], probes: usize) -> Vec<(f32, usize)> {
        let mut nearest = Vec::with_capacity(probes + 1);
        for (i, center) in self.centers.chunks_exact(question.len()).enumerate() {
            offer(&mut nearest, probes, (distance(center, question), i));
        }
        let mut best = Vec::with_capacity(TOP + 1);
        for (_, id) in nearest {
            let group = &self.groups[id];
            scan(&group.vectors, &group.rows, question, &mut best);
        }
        best
    }
}

/// Compares a question with all vectors of one group.
fn scan(vectors: &[f32], rows: &[usize], question: &[f32], best: &mut Vec<(f32, usize)>) {
    for (vector, row) in vectors.chunks_exact(question.len()).zip(rows) {
        offer(best, TOP, (distance(vector, question), *row));
    }
}

/// Keeps the smallest pairs of distance and id in order.
fn offer(best: &mut Vec<(f32, usize)>, limit: usize, pair: (f32, usize)) {
    if best.len() == limit && pair >= best[limit - 1] {
        return;
    }
    let place = best.partition_point(|other| *other <= pair);
    best.insert(place, pair);
    best.truncate(limit);
}

/// The squared distance between two vectors.
fn distance(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum()
}

fn closest(centers: &[f32], vector: &[f32]) -> usize {
    let mut best = (f32::MAX, 0);
    for (i, center) in centers.chunks_exact(vector.len()).enumerate() {
        let far = distance(center, vector);
        if far < best.0 {
            best = (far, i);
        }
    }
    best.1
}

/// Moves the centers to the middle of the vectors around them, a few times.
fn train(vectors: &[f32], dim: usize, groups: usize) -> Vec<f32> {
    let count = vectors.len() / dim;
    let sample = count.min(groups * 50);
    let vector = |row: usize| &vectors[row * dim..][..dim];
    let mut centers: Vec<f32> = (0..groups)
        .flat_map(|i| vector(i * count / groups))
        .copied()
        .collect();
    for _ in 0..ROUNDS {
        let mut sums = vec![0.0; groups * dim];
        let mut sizes = vec![0; groups];
        for i in 0..sample {
            let vector = vector(i * count / sample);
            let group = closest(&centers, vector);
            sizes[group] += 1;
            for (sum, value) in sums[group * dim..].iter_mut().zip(vector) {
                *sum += value;
            }
        }
        let rows = centers.chunks_exact_mut(dim).zip(sums.chunks_exact(dim));
        for ((center, sums), size) in rows.zip(sizes) {
            if size > 0 {
                for (value, sum) in center.iter_mut().zip(sums) {
                    *value = ((sum / size as f32) as f64 + 0.5).floor() as f32;
                }
            }
        }
    }
    centers
}

fn build(vectors: &[f32], dim: usize, group_count: usize) -> Index {
    let centers = train(vectors, dim, group_count);
    let mut groups = vec![Group::default(); group_count];
    for (row, vector) in vectors.chunks_exact(dim).enumerate() {
        let group = &mut groups[closest(&centers, vector)];
        group.rows.push(row);
        group.vectors.extend(vector);
    }
    Index { centers, groups }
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
    let groups: usize = args.next().unwrap();
    let probes: usize = args.next().unwrap();
    let question_count: usize = args.next().unwrap();
    let mut rng = Rng { state: 8201 };
    let topics: Vec<i64> = (0..TOPICS * dim).map(|_| rng.step(60)).collect();
    let vectors = make_vectors(count, dim, &topics, &mut rng);
    let questions = make_vectors(question_count, dim, &topics, &mut rng);
    let index = build(&vectors, dim, groups);
    let sizes = index.groups.iter().map(|group| group.rows.len());
    let largest = sizes.max().unwrap();
    let all_rows: Vec<usize> = (0..count).collect();
    let mut wanted = 0;
    let mut found = 0;
    let mut sum = 0.0;
    let mut checksum = 0;
    for (i, question) in questions.chunks_exact(dim).enumerate() {
        let best = index.search(question, probes);
        for (far, row) in &best {
            sum += *far as f64;
            checksum = (checksum * 31 + row) % 1000000007;
        }
        if i.is_multiple_of(10) {
            let mut exact = Vec::with_capacity(TOP + 1);
            scan(&vectors, &all_rows, question, &mut exact);
            wanted += exact.len();
            found += exact.iter().filter(|pair| best.contains(pair)).count();
        }
    }
    let recall = found as f64 / wanted as f64;
    println!(
        "ivf_search vectors={count} groups={groups} largest={largest} questions={question_count} recall={recall:.4} sum={sum:.0} checksum={checksum}"
    );
}

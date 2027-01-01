//! Stores vectors in a few bytes each and searches them in that form, as large vector
//! stores do: every vector is cut into parts, and each part becomes the number of the
//! closest entry in a code book.
//!
//! A question looks up its distance to every code once. The best hundred vectors are
//! then compared in full. The numbers are whole, as in vectors stored with
//! 8 bits, so all sums are exact.
const TOP: usize = 10;
const SHORTLIST: usize = 100;
const ROUNDS: usize = 5;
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

/// Turns one part of a vector into the number of its closest entry.
struct Book {
    /// The first of the numbers that belong to this part.
    start: usize,
    width: usize,
    entries: Vec<f32>,
}

impl Book {
    /// The squared distances between all entries and this part of a vector.
    fn distances<'a>(&'a self, vector: &'a [f32]) -> impl Iterator<Item = f32> + 'a {
        let part = &vector[self.start..][..self.width];
        let entries = self.entries.chunks_exact(self.width);
        entries.map(move |entry| distance(entry, part))
    }

    fn closest(&self, vector: &[f32]) -> usize {
        let mut best = (f32::MAX, 0);
        for (entry, far) in self.distances(vector).enumerate() {
            if far < best.0 {
                best = (far, entry);
            }
        }
        best.1
    }

    /// Moves each entry to the middle of the parts that are closest to it.
    fn improve<'a>(&mut self, vectors: impl Iterator<Item = &'a [f32]>) {
        let mut sums = vec![0.0; self.entries.len()];
        let mut sizes = vec![0; self.entries.len() / self.width];
        for vector in vectors {
            let entry = self.closest(vector);
            sizes[entry] += 1;
            let part = &vector[self.start..][..self.width];
            for (sum, value) in sums[entry * self.width..].iter_mut().zip(part) {
                *sum += value;
            }
        }
        let entries = self.entries.chunks_exact_mut(self.width);
        for ((entry, sums), size) in entries.zip(sums.chunks_exact(self.width)).zip(sizes) {
            if size > 0 {
                for (value, sum) in entry.iter_mut().zip(sums) {
                    *value = ((sum / size as f32) as f64 + 0.5).floor() as f32;
                }
            }
        }
    }
}

struct Index {
    books: Vec<Book>,
    /// One byte for each part of each vector.
    codes: Vec<u8>,
}

impl Index {
    /// The vectors whose codes are closest to a question, best first.
    fn search(&self, question: &[f32], limit: usize) -> Vec<(f32, usize)> {
        let tables: Vec<Vec<f32>> = self
            .books
            .iter()
            .map(|book| book.distances(question).collect())
            .collect();
        let mut best = Vec::with_capacity(limit + 1);
        for (id, codes) in self.codes.chunks_exact(tables.len()).enumerate() {
            let far = codes
                .iter()
                .zip(&tables)
                .map(|(code, table)| table[*code as usize])
                .sum();
            offer(&mut best, limit, (far, id));
        }
        best
    }
}

fn build(vectors: &[f32], dim: usize, parts: usize, entries: usize) -> Index {
    let count = vectors.len() / dim;
    let sample = count.min(entries * 20);
    let vector = |row: usize| &vectors[row * dim..][..dim];
    let width = dim / parts;
    let mut books = Vec::with_capacity(parts);
    for part in 0..parts {
        let start = part * width;
        let first =
            (0..entries).flat_map(|entry| &vector(entry * count / entries)[start..][..width]);
        let mut book = Book {
            start,
            width,
            entries: first.copied().collect(),
        };
        for _ in 0..ROUNDS {
            book.improve((0..sample).map(|i| vector(i * count / sample)));
        }
        books.push(book);
    }
    let codes = vectors
        .chunks_exact(dim)
        .flat_map(|vector| books.iter().map(|book| book.closest(vector) as u8))
        .collect();
    Index { books, codes }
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

/// Compares a question in full with some of the vectors.
fn compare(
    vectors: &[f32],
    ids: impl Iterator<Item = usize>,
    question: &[f32],
) -> Vec<(f32, usize)> {
    let mut best = Vec::with_capacity(TOP + 1);
    for id in ids {
        let vector = &vectors[id * question.len()..][..question.len()];
        offer(&mut best, TOP, (distance(vector, question), id));
    }
    best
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
    let parts: usize = args.next().unwrap();
    let entries: usize = args.next().unwrap();
    let question_count: usize = args.next().unwrap();
    let mut rng = Rng { state: 8401 };
    let topics: Vec<i64> = (0..TOPICS * dim).map(|_| rng.step(60)).collect();
    let vectors = make_vectors(count, dim, &topics, &mut rng);
    let questions = make_vectors(question_count, dim, &topics, &mut rng);
    let index = build(&vectors, dim, parts, entries);
    let mut short_found = 0;
    let mut found = 0;
    let mut sum = 0.0;
    let mut checksum = 0;
    for (row, question) in questions.chunks_exact(dim).enumerate() {
        let shortlist = index.search(question, SHORTLIST);
        let shortlist: Vec<usize> = shortlist.into_iter().map(|(_, id)| id).collect();
        let best = compare(&vectors, shortlist.iter().copied(), question);
        for (far, id) in &best {
            sum += *far as f64;
            checksum = (checksum * 31 + id) % 1000000007;
        }
        if row.is_multiple_of(10) {
            for pair in compare(&vectors, 0..count, question) {
                short_found += usize::from(shortlist[..TOP].contains(&pair.1));
                found += usize::from(best.contains(&pair));
            }
        }
    }
    for code in &index.codes {
        checksum = (checksum * 31 + *code as usize) % 1000000007;
    }
    let wanted = (question_count.div_ceil(10) * TOP) as f64;
    println!(
        "product_quantization vectors={count} bytes={} questions={question_count} recall={:.4} reranked={:.4} sum={sum:.0} checksum={checksum}",
        count * parts,
        short_found as f64 / wanted,
        found as f64 / wanted
    );
}

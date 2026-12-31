//! Finds the ten passages that are closest to each question by comparing the question
//! with every stored vector, as a small vector store does.
//!
//! Half of the questions may only see the passages of one customer. All questions go
//! over the vectors together, one part that fits in the cache at a time, and
//! the loops use AVX2 and FMA when the processor has them.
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

/// Rows that all questions see before the next rows are read.
const PART: usize = 1024;

/// Vectors of length 1, one after another, so a dot product says how alike two are.
struct Index {
    dim: usize,
    vectors: Vec<f32>,
    customers: Vec<i64>,
}

/// The best rows of one question with their scores, best first.
struct Search<'a> {
    question: &'a [f32],
    customer: Option<i64>,
    best: Vec<(f32, usize)>,
}

impl Search<'_> {
    #[inline(always)]
    fn offer(&mut self, score: f32, row: usize) {
        if self.best.len() < TOP || score > self.best[TOP - 1].0 {
            self.insert(score, row);
        }
    }

    #[cold]
    fn insert(&mut self, score: f32, row: usize) {
        let place = self.best.partition_point(|(other, _)| *other >= score);
        self.best.insert(place, (score, row));
        self.best.truncate(TOP);
    }
}

impl Index {
    fn search(&self, searches: &mut [Search]) {
        #[cfg(target_arch = "x86_64")]
        if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") {
            // SAFETY: The processor has AVX2 and FMA, as checked above.
            return unsafe { self.search_avx2(searches) };
        }
        self.search_with(searches, dot);
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma")]
    fn search_avx2(&self, searches: &mut [Search]) {
        self.search_with(searches, |a, b| dot_avx2(a, b));
    }

    #[inline(always)]
    fn search_with(&self, searches: &mut [Search], dot: impl Fn(&[f32], &[f32]) -> f32) {
        let dim = self.dim;
        for (part, vectors) in self.vectors.chunks(PART * dim).enumerate() {
            for search in &mut *searches {
                for (i, vector) in vectors.chunks_exact(dim).enumerate() {
                    let row = part * PART + i;
                    if search.customer.is_none_or(|own| self.customers[row] == own) {
                        search.offer(dot(vector, search.question), row);
                    }
                }
            }
        }
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

#[cfg(target_arch = "x86_64")]
#[inline]
#[target_feature(enable = "avx2,fma")]
fn dot_avx2(a: &[f32], b: &[f32]) -> f32 {
    use std::arch::x86_64::*;
    let mut sums = [_mm256_setzero_ps(); 4];
    let (a, a_rest) = a.as_chunks::<32>();
    let (b, b_rest) = b.as_chunks::<32>();
    for (a, b) in a.iter().zip(b) {
        for (i, sum) in sums.iter_mut().enumerate() {
            // SAFETY: Both arrays hold four vectors of eight numbers.
            let (a, b) = unsafe {
                let (a, b) = (a.as_ptr().add(8 * i), b.as_ptr().add(8 * i));
                (_mm256_loadu_ps(a), _mm256_loadu_ps(b))
            };
            *sum = _mm256_fmadd_ps(a, b, *sum);
        }
    }
    let [a, b, c, d] = sums;
    let eight = _mm256_add_ps(_mm256_add_ps(a, b), _mm256_add_ps(c, d));
    let four = _mm_add_ps(
        _mm256_castps256_ps128(eight),
        _mm256_extractf128_ps::<1>(eight),
    );
    let two = _mm_add_ps(four, _mm_movehl_ps(four, four));
    let one = _mm_add_ss(two, _mm_movehdup_ps(two));
    _mm_cvtss_f32(one) + dot(a_rest, b_rest)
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
    let mut searches: Vec<Search> = questions
        .chunks_exact(dim)
        .enumerate()
        .map(|(i, question)| Search {
            question,
            customer: (i % 2 == 1).then(|| index.customers[sources[i]]),
            best: Vec::with_capacity(TOP + 1),
        })
        .collect();
    index.search(&mut searches);
    for (search, source) in searches.iter().zip(&sources) {
        let best = &search.best;
        found += usize::from(best[0].1 == *source);
        for (score, row) in best {
            sum += *score as f64;
            checksum = (checksum * 31 + row) % 1000000007;
        }
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    println!(
        "flat_search vectors={count} dim={dim} questions={question_count} found={found} sum={sum:.3} checksum={checksum}"
    );
}

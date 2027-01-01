//! Finds the closest vectors without a look at all of them: the vectors are sorted into
//! groups, and a question only reads the few groups whose centers are closest.
//!
//! Every tenth question is also compared with all vectors, to measure how many of the
//! true answers were found. All numbers are stored with 8 bits, and AVX2 compares
//! sixteen of them at once when the processor has it.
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
    rows: Vec<u32>,
    vectors: Vec<i8>,
}

struct Index {
    centers: Vec<i8>,
    groups: Vec<Group>,
}

type Pairs = Vec<(i32, u32)>;

/// The totals that the program prints.
#[derive(Default)]
struct Totals {
    largest: usize,
    wanted: usize,
    found: usize,
    sum: i64,
    checksum: u64,
}

#[inline(always)]
fn scan(
    vectors: &[i8],
    rows: impl Iterator<Item = u32>,
    question: &[i8],
    best: &mut Pairs,
    limit: usize,
    distance: impl Fn(&[i8], &[i8]) -> i32,
) {
    let mut worst = best.last().copied().filter(|_| best.len() == limit);
    for (vector, row) in vectors.chunks_exact(question.len()).zip(rows) {
        let pair = (distance(vector, question), row);
        if worst.is_none_or(|worst| pair < worst) {
            let place = best.partition_point(|other| *other <= pair);
            best.insert(place, pair);
            best.truncate(limit);
            worst = best.last().copied().filter(|_| best.len() == limit);
        }
    }
}

/// The squared distance between two vectors.
fn distance(a: &[i8], b: &[i8]) -> i32 {
    let gaps = a.iter().zip(b).map(|(a, b)| *a as i32 - *b as i32);
    gaps.map(|gap| gap * gap).sum()
}

#[cfg(target_arch = "x86_64")]
#[inline]
#[target_feature(enable = "avx2")]
fn distance_avx2(a: &[i8], b: &[i8]) -> i32 {
    use std::arch::x86_64::*;
    let mut sums = _mm256_setzero_si256();
    let (a, a_rest) = a.as_chunks::<16>();
    let (b, b_rest) = b.as_chunks::<16>();
    for (a, b) in a.iter().zip(b) {
        // SAFETY: Both arrays hold sixteen bytes.
        let (a, b) = unsafe {
            (
                _mm_loadu_si128(a.as_ptr().cast()),
                _mm_loadu_si128(b.as_ptr().cast()),
            )
        };
        let gaps = _mm256_sub_epi16(_mm256_cvtepi8_epi16(a), _mm256_cvtepi8_epi16(b));
        sums = _mm256_add_epi32(sums, _mm256_madd_epi16(gaps, gaps));
    }
    let four = _mm_add_epi32(
        _mm256_castsi256_si128(sums),
        _mm256_extracti128_si256::<1>(sums),
    );
    let two = _mm_add_epi32(four, _mm_unpackhi_epi64(four, four));
    let one = _mm_add_epi32(two, _mm_shuffle_epi32::<1>(two));
    _mm_cvtsi128_si32(one) + distance(a_rest, b_rest)
}

#[inline(always)]
fn closest(centers: &[i8], vector: &[i8], distance: impl Fn(&[i8], &[i8]) -> i32) -> usize {
    let mut best = (i32::MAX, 0);
    for (i, center) in centers.chunks_exact(vector.len()).enumerate() {
        let far = distance(center, vector);
        if far < best.0 {
            best = (far, i);
        }
    }
    best.1
}

/// Moves the centers to the middle of the vectors around them, a few times.
#[inline(always)]
fn train(
    vectors: &[i8],
    dim: usize,
    groups: usize,
    distance: impl Fn(&[i8], &[i8]) -> i32,
) -> Vec<i8> {
    let count = vectors.len() / dim;
    let sample = count.min(groups * 50);
    let vector = |row: usize| &vectors[row * dim..][..dim];
    let mut centers: Vec<i8> = (0..groups)
        .flat_map(|i| vector(i * count / groups))
        .copied()
        .collect();
    let mut sums = vec![0; groups * dim];
    let mut sizes = vec![0; groups];
    for _ in 0..ROUNDS {
        sums.fill(0);
        sizes.fill(0);
        for i in 0..sample {
            let vector = vector(i * count / sample);
            let group = closest(&centers, vector, &distance);
            sizes[group] += 1;
            for (sum, value) in sums[group * dim..][..dim].iter_mut().zip(vector) {
                *sum += *value as i32;
            }
        }
        let rows = centers.chunks_exact_mut(dim).zip(sums.chunks_exact(dim));
        for ((center, sums), size) in rows.zip(&sizes) {
            if *size > 0 {
                for (value, sum) in center.iter_mut().zip(sums) {
                    *value = ((*sum as f32 / *size as f32) as f64 + 0.5).floor() as i8;
                }
            }
        }
    }
    centers
}

#[inline(always)]
fn build(
    vectors: &[i8],
    dim: usize,
    group_count: usize,
    distance: impl Fn(&[i8], &[i8]) -> i32,
) -> Index {
    let centers = train(vectors, dim, group_count, &distance);
    let mut groups = vec![Group::default(); group_count];
    for (row, vector) in vectors.chunks_exact(dim).enumerate() {
        let group = &mut groups[closest(&centers, vector, &distance)];
        group.rows.push(row as u32);
        group.vectors.extend_from_slice(vector);
    }
    Index { centers, groups }
}

#[inline(always)]
fn answer_with(
    vectors: &[i8],
    questions: &[i8],
    dim: usize,
    groups: usize,
    probes: usize,
    distance: impl Fn(&[i8], &[i8]) -> i32,
) -> Totals {
    let index = build(vectors, dim, groups, &distance);
    let sizes = index.groups.iter().map(|group| group.rows.len());
    let mut totals = Totals {
        largest: sizes.max().unwrap(),
        ..Totals::default()
    };
    let mut nearest = Vec::with_capacity(probes + 1);
    let mut best = Vec::with_capacity(TOP + 1);
    let mut exact = Vec::with_capacity(TOP + 1);
    for (i, question) in questions.chunks_exact(dim).enumerate() {
        nearest.clear();
        scan(
            &index.centers,
            0..,
            question,
            &mut nearest,
            probes,
            &distance,
        );
        best.clear();
        for (_, id) in &nearest {
            let group = &index.groups[*id as usize];
            let rows = group.rows.iter().copied();
            scan(&group.vectors, rows, question, &mut best, TOP, &distance);
        }
        for (far, row) in &best {
            totals.sum += *far as i64;
            totals.checksum = (totals.checksum * 31 + *row as u64) % 1000000007;
        }
        if i.is_multiple_of(10) {
            exact.clear();
            scan(vectors, 0.., question, &mut exact, TOP, &distance);
            totals.wanted += exact.len();
            totals.found += exact.iter().filter(|pair| best.contains(pair)).count();
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn answer_avx2(
    vectors: &[i8],
    questions: &[i8],
    dim: usize,
    groups: usize,
    probes: usize,
) -> Totals {
    answer_with(vectors, questions, dim, groups, probes, |a, b| {
        distance_avx2(a, b)
    })
}

fn answer(vectors: &[i8], questions: &[i8], dim: usize, groups: usize, probes: usize) -> Totals {
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") {
        // SAFETY: The processor has AVX2, as checked above.
        return unsafe { answer_avx2(vectors, questions, dim, groups, probes) };
    }
    answer_with(vectors, questions, dim, groups, probes, distance)
}

/// Vectors that lie around some topics.
fn make_vectors(count: usize, dim: usize, topics: &[i64], rng: &mut Rng) -> Vec<i8> {
    let mut values = Vec::with_capacity(count * dim);
    for _ in 0..count {
        let topic = rng.next() as usize % TOPICS;
        let center = &topics[topic * dim..][..dim];
        values.extend(center.iter().map(|value| (value + rng.step(45)) as i8));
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
    let Totals {
        largest,
        wanted,
        found,
        sum,
        checksum,
    } = answer(&vectors, &questions, dim, groups, probes);
    let recall = found as f64 / wanted as f64;
    println!(
        "ivf_search vectors={count} groups={groups} largest={largest} questions={question_count} recall={recall:.4} sum={sum} checksum={checksum}"
    );
}

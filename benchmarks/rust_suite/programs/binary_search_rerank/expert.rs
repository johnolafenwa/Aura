//! Searches vectors in two steps, as large vector stores do to save memory: first by one
//! bit for each number, then in full for the best hundred.
//!
//! The number of vectors at each count of different bits shows which of them can be in the
//! hundred, so none is moved around during the scan.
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

/// The totals that the program prints.
#[derive(Default)]
struct Totals {
    found: usize,
    different: u64,
    sum: u64,
    checksum: u64,
}

/// The vectors with the fewest different bits and lowest numbers, with their total.
#[inline(always)]
fn find_shortlist(bits: &[u64], own: &[u64], counts: &mut [u32], shortlist: &mut Vec<u32>) -> u64 {
    match own.len() {
        2 => count_bits::<2>(bits, own, counts),
        4 => count_bits::<4>(bits, own, counts),
        _ => {
            for (count, bits) in counts.iter_mut().zip(bits.chunks_exact(own.len())) {
                *count = bits
                    .iter()
                    .zip(own)
                    .map(|(a, b)| (a ^ b).count_ones())
                    .sum();
            }
        }
    }
    let mut sizes = vec![0u32; own.len() * 64 + 1];
    for count in &*counts {
        sizes[*count as usize] += 1;
    }
    // Everything below this count is in, and at this count the lowest numbers.
    let mut limit = 0;
    let mut below = 0;
    while limit + 1 < sizes.len() && below + (sizes[limit] as usize) < SHORTLIST {
        below += sizes[limit] as usize;
        limit += 1;
    }
    let mut last = SHORTLIST - below;
    shortlist.clear();
    let mut different = 0;
    for (id, count) in counts.iter().enumerate() {
        let count = *count as usize;
        if count < limit || (count == limit && last > 0) {
            last -= usize::from(count == limit);
            shortlist.push(id as u32);
            different += count as u64;
        }
    }
    different
}

#[inline(always)]
fn count_bits<const WORDS: usize>(bits: &[u64], own: &[u64], counts: &mut [u32]) {
    let own: &[u64; WORDS] = own.try_into().unwrap();
    for (count, bits) in counts.iter_mut().zip(bits.as_chunks::<WORDS>().0) {
        *count = (0..WORDS).map(|i| (bits[i] ^ own[i]).count_ones()).sum();
    }
}

#[inline(always)]
fn compare(
    vectors: &[i8],
    ids: impl Iterator<Item = u32>,
    question: &[i8],
    best: &mut Vec<(i32, u32)>,
    distance: impl Fn(&[i8], &[i8]) -> i32,
) {
    best.clear();
    for id in ids {
        let vector = &vectors[id as usize * question.len()..][..question.len()];
        offer(best, TOP, (distance(vector, question), id));
    }
}

/// Keeps the smallest pairs of distance and id in order.
fn offer(best: &mut Vec<(i32, u32)>, limit: usize, pair: (i32, u32)) {
    if best.len() == limit && pair >= best[limit - 1] {
        return;
    }
    let place = best.partition_point(|other| *other <= pair);
    best.insert(place, pair);
    best.truncate(limit);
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
fn pack_bits(vectors: &[i8], dim: usize) -> Vec<u64> {
    let parts = vectors
        .chunks_exact(dim)
        .flat_map(|vector| vector.chunks(64));
    parts
        .map(|part| {
            let bits = part.iter().enumerate();
            bits.fold(0, |word, (i, value)| word | u64::from(*value > 0) << i)
        })
        .collect()
}

#[inline(always)]
fn search_with(
    vectors: &[i8],
    questions: &[i8],
    dim: usize,
    distance: impl Fn(&[i8], &[i8]) -> i32,
) -> Totals {
    let count = vectors.len() / dim;
    let bits = pack_bits(vectors, dim);
    let question_bits = pack_bits(questions, dim);
    let question_bits = question_bits.chunks_exact(dim.div_ceil(64));
    let mut counts = vec![0; count];
    let mut shortlist = Vec::with_capacity(SHORTLIST);
    let mut best = Vec::with_capacity(TOP + 1);
    let mut exact = Vec::with_capacity(TOP + 1);
    let mut totals = Totals::default();
    for (row, (question, own)) in questions.chunks_exact(dim).zip(question_bits).enumerate() {
        totals.different += find_shortlist(&bits, own, &mut counts, &mut shortlist);
        let ids = shortlist.iter().copied();
        compare(vectors, ids, question, &mut best, &distance);
        for (far, id) in &best {
            totals.sum += *far as u64;
            totals.checksum = (totals.checksum * 31 + *id as u64) % 1000000007;
        }
        if row.is_multiple_of(10) {
            compare(vectors, 0..count as u32, question, &mut exact, &distance);
            totals.found += exact.iter().filter(|pair| best.contains(pair)).count();
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,popcnt")]
fn search_avx2(vectors: &[i8], questions: &[i8], dim: usize) -> Totals {
    search_with(vectors, questions, dim, |a, b| distance_avx2(a, b))
}

fn search(vectors: &[i8], questions: &[i8], dim: usize) -> Totals {
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("popcnt") {
        // SAFETY: The processor has AVX2 and POPCNT, as checked above.
        return unsafe { search_avx2(vectors, questions, dim) };
    }
    search_with(vectors, questions, dim, distance)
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
    let question_count: usize = args.next().unwrap();
    let mut rng = Rng { state: 8601 };
    let topics: Vec<i64> = (0..TOPICS * dim).map(|_| rng.step(60)).collect();
    let vectors = make_vectors(count, dim, &topics, &mut rng);
    let questions = make_vectors(question_count, dim, &topics, &mut rng);

    let started = Instant::now();
    let Totals {
        found,
        different,
        sum,
        checksum,
    } = search(&vectors, &questions, dim);
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let recall = found as f64 / (question_count.div_ceil(10) * TOP) as f64;
    println!(
        "binary_search_rerank vectors={count} dim={dim} questions={question_count} recall={recall:.4} different={different} sum={sum} checksum={checksum}"
    );
}

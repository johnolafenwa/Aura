//! Joins the results of a keyword search and a vector search into one short list for a
//! language model, with little repetition in it.
//!
//! Places in both lists count (reciprocal rank fusion), new passages get a small bonus,
//! and a document gives at most two passages. Then passages are picked one by one: each
//! must fit the question and differ from those already picked (MMR). Lists with a place
//! for each passage replace the hash maps, and vectors have 8 bits for each number.

const TOPICS: usize = 50;
/// How many results each search gives, and how many go on to the last step.
const RESULTS: usize = 60;
const CANDIDATES: usize = 40;
const PICKS: usize = 10;
const PASSAGES_FOR_EACH: usize = 2;
const RANK_SHIFT: f64 = 60.0;
const KEYWORD_WEIGHT: f64 = 0.8;
const VECTOR_WEIGHT: f64 = 1.0;
/// How much a fit counts against a difference.
const FIT: f64 = 0.6;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }

    /// A number from zero up to a limit.
    fn below(&mut self, limit: usize) -> usize {
        self.next() as usize % limit
    }

    /// A whole number between -limit and limit.
    fn step(&mut self, limit: i64) -> i64 {
        self.next() % (2 * limit + 1) - limit
    }
}

struct Passages {
    dim: usize,
    documents: Vec<u32>,
    /// What a score is multiplied with, because new passages count more.
    bonuses: Vec<f64>,
    vectors: Vec<i8>,
    /// The length of each vector.
    lengths: Vec<f64>,
}

#[derive(Clone, Copy)]
struct Hit {
    score: f64,
    id: usize,
}

/// Lists that every question uses again. Those with a place for each passage or document
/// are clear again after each use.
struct Lists {
    scores: Vec<f64>,
    seen: Vec<bool>,
    taken: Vec<u8>,
    ids: Vec<usize>,
    left: Vec<(Hit, f64)>,
}

/// The totals that the program prints.
#[derive(Default)]
struct Totals {
    fused_repetition: f64,
    picked_repetition: f64,
    results: usize,
    sum: f64,
    checksum: usize,
}

/// Joins two lists of results, best first.
fn fuse(
    keyword: &[usize],
    vector: &[usize],
    passages: &Passages,
    lists: &mut Lists,
    fused: &mut Vec<Hit>,
) {
    let Lists {
        scores, taken, ids, ..
    } = lists;
    ids.clear();
    for (results, weight) in [(keyword, KEYWORD_WEIGHT), (vector, VECTOR_WEIGHT)] {
        for (place, id) in results.iter().enumerate() {
            if scores[*id] == 0.0 {
                ids.push(*id);
            }
            scores[*id] += weight / (RANK_SHIFT + (place + 1) as f64);
        }
    }
    fused.clear();
    fused.extend(ids.iter().map(|&id| {
        let score = std::mem::take(&mut scores[id]) * passages.bonuses[id];
        Hit { score, id }
    }));
    fused.sort_unstable_by(|a, b| b.score.total_cmp(&a.score).then(a.id.cmp(&b.id)));
    fused.retain(|result| {
        let count = &mut taken[passages.documents[result.id] as usize];
        *count += 1;
        *count as usize <= PASSAGES_FOR_EACH
    });
    for id in ids {
        taken[passages.documents[*id] as usize] = 0;
    }
    fused.truncate(CANDIDATES);
}

impl Passages {
    /// The cosine of the angle between two vectors.
    #[inline(always)]
    fn similarity(&self, a: usize, b: usize, dot: impl Fn(&[i8], &[i8]) -> i32) -> f64 {
        let vector = |id: usize| &self.vectors[id * self.dim..][..self.dim];
        dot(vector(a), vector(b)) as f64 / (self.lengths[a] * self.lengths[b])
    }

    /// Picks results that fit well and are not close to those picked before.
    #[inline(always)]
    fn diversify(
        &self,
        results: &[Hit],
        left: &mut Vec<(Hit, f64)>,
        picked: &mut Vec<usize>,
        dot: impl Fn(&[i8], &[i8]) -> i32,
    ) {
        let highest = results[0].score;
        left.clear();
        left.extend(results.iter().map(|result| (*result, 0.0)));
        picked.clear();
        while !left.is_empty() && picked.len() < PICKS {
            let mut best = (-2.0, 0);
            for (i, (result, closest)) in left.iter().enumerate() {
                let value = FIT * result.score / highest - (1.0 - FIT) * closest;
                if value > best.0 {
                    best = (value, i);
                }
            }
            let (chosen, _) = left.remove(best.1);
            picked.push(chosen.id);
            if picked.len() == PICKS {
                break;
            }
            for (result, closest) in &mut *left {
                *closest = closest.max(self.similarity(chosen.id, result.id, &dot));
            }
        }
    }

    /// The mean similarity of all pairs in a list.
    #[inline(always)]
    fn repetition(&self, ids: &[usize], dot: impl Fn(&[i8], &[i8]) -> i32) -> f64 {
        let mut total = 0.0;
        let mut pairs = 0;
        for (i, a) in ids.iter().enumerate() {
            for b in &ids[..i] {
                total += self.similarity(*a, *b, &dot);
                pairs += 1;
            }
        }
        total / pairs as f64
    }
}

fn dot(a: &[i8], b: &[i8]) -> i32 {
    a.iter().zip(b).map(|(a, b)| *a as i32 * *b as i32).sum()
}

#[cfg(target_arch = "x86_64")]
#[inline]
#[target_feature(enable = "avx2")]
fn dot_avx2(a: &[i8], b: &[i8]) -> i32 {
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
        let products = _mm256_madd_epi16(_mm256_cvtepi8_epi16(a), _mm256_cvtepi8_epi16(b));
        sums = _mm256_add_epi32(sums, products);
    }
    let four = _mm_add_epi32(
        _mm256_castsi256_si128(sums),
        _mm256_extracti128_si256::<1>(sums),
    );
    let two = _mm_add_epi32(four, _mm_unpackhi_epi64(four, four));
    let one = _mm_add_epi32(two, _mm_shuffle_epi32::<1>(two));
    _mm_cvtsi128_si32(one) + dot(a_rest, b_rest)
}

#[inline(always)]
fn answer_with(
    passages: &Passages,
    question_count: usize,
    rng: &mut Rng,
    dot: impl Fn(&[i8], &[i8]) -> i32,
) -> Totals {
    let count = passages.lengths.len();
    let mut lists = Lists {
        scores: vec![0.0; count],
        seen: vec![false; count],
        taken: vec![0; count],
        ids: Vec::with_capacity(2 * RESULTS),
        left: Vec::with_capacity(CANDIDATES),
    };
    let mut totals = Totals::default();
    let mut keyword = Vec::with_capacity(RESULTS);
    let mut vector = Vec::with_capacity(RESULTS);
    let mut fused = Vec::with_capacity(2 * RESULTS);
    let mut picked = Vec::with_capacity(PICKS);
    for _ in 0..question_count {
        let topic = rng.below(TOPICS);
        make_results(topic, rng, &mut lists.seen, &mut keyword);
        make_results(topic, rng, &mut lists.seen, &mut vector);
        fuse(&keyword, &vector, passages, &mut lists, &mut fused);
        passages.diversify(&fused, &mut lists.left, &mut picked, &dot);
        lists.ids.clear();
        let first = fused.iter().take(PICKS).map(|result| result.id);
        lists.ids.extend(first);
        totals.fused_repetition += passages.repetition(&lists.ids, &dot);
        totals.picked_repetition += passages.repetition(&picked, &dot);
        totals.results += fused.len();
        for result in &fused {
            totals.sum += result.score;
        }
        for id in &picked {
            totals.checksum = (totals.checksum * 31 + id) % 1000000007;
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn answer_avx2(passages: &Passages, question_count: usize, rng: &mut Rng) -> Totals {
    answer_with(passages, question_count, rng, |a, b| dot_avx2(a, b))
}

fn answer(passages: &Passages, question_count: usize, rng: &mut Rng) -> Totals {
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") {
        // SAFETY: The processor has AVX2, as checked above.
        return unsafe { answer_avx2(passages, question_count, rng) };
    }
    answer_with(passages, question_count, rng, dot)
}

/// Results of one search: most are about the topic. Each passage comes once.
fn make_results(topic: usize, rng: &mut Rng, seen: &mut [bool], results: &mut Vec<usize>) {
    let count = seen.len();
    results.clear();
    while results.len() < RESULTS {
        let mut id = rng.below(count);
        if rng.below(4) > 0 {
            id = id / TOPICS * TOPICS + topic;
        }
        if id < count && !seen[id] {
            seen[id] = true;
            results.push(id);
        }
    }
    for id in results {
        seen[*id] = false;
    }
}

fn make_passages(count: usize, dim: usize, rng: &mut Rng) -> Passages {
    let topics: Vec<i64> = (0..TOPICS * dim).map(|_| rng.step(60)).collect();
    let mut passages = Passages {
        dim,
        documents: Vec::with_capacity(count),
        bonuses: Vec::with_capacity(count),
        vectors: Vec::with_capacity(count * dim),
        lengths: Vec::with_capacity(count),
    };
    for id in 0..count {
        let mut squares = 0;
        for value in &topics[id % TOPICS * dim..][..dim] {
            let value = value + rng.step(60);
            squares += value * value;
            passages.vectors.push(value as i8);
        }
        passages.lengths.push((squares as f64).sqrt());
        passages.documents.push(rng.below(count / 5) as u32);
        let age = rng.below(1000) as f64;
        passages.bonuses.push(1.0 + 0.2 / (1.0 + age / 30.0));
    }
    passages
}

fn main() {
    let mut args = std::env::args().skip(1).map(|arg| arg.parse().unwrap());
    let count: usize = args.next().unwrap();
    let dim: usize = args.next().unwrap();
    let question_count: usize = args.next().unwrap();
    let mut rng = Rng { state: 8701 };
    let passages = make_passages(count, dim, &mut rng);
    let Totals {
        fused_repetition,
        picked_repetition,
        results,
        sum,
        checksum,
    } = answer(&passages, question_count, &mut rng);
    let questions = question_count as f64;
    println!(
        "rank_fusion passages={count} questions={question_count} results={results} sum={sum:.4} repetition={:.4} picked={:.4} checksum={checksum}",
        fused_repetition / questions,
        picked_repetition / questions
    );
}

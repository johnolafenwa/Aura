//! Joins the results of a keyword search and a vector search into one short list for a
//! language model, with little repetition in it.
//!
//! Places in both lists count (reciprocal rank fusion), new passages get a small bonus,
//! and a document gives at most two passages. Then passages are picked one by one: each
//! must fit the question and differ from those already picked (MMR). The numbers in the
//! vectors are whole, so all sums are exact.
use std::collections::{HashMap, HashSet};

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

struct Passage {
    document: usize,
    /// Days since the last change.
    age: usize,
    vector: Vec<f32>,
    /// The length of the vector.
    length: f64,
}

#[derive(Clone, Copy)]
struct Hit {
    score: f64,
    id: usize,
}

/// Adds a share for each place in one list.
fn add_places(scores: &mut HashMap<usize, f64>, results: &[usize], weight: f64) {
    for (place, id) in results.iter().enumerate() {
        *scores.entry(*id).or_default() += weight / (RANK_SHIFT + (place + 1) as f64);
    }
}

/// Joins two lists of results, best first.
fn fuse(keyword: &[usize], vector: &[usize], passages: &[Passage]) -> Vec<Hit> {
    let mut scores = HashMap::new();
    add_places(&mut scores, keyword, KEYWORD_WEIGHT);
    add_places(&mut scores, vector, VECTOR_WEIGHT);
    let mut results: Vec<Hit> = scores
        .into_iter()
        .map(|(id, score)| {
            let bonus = 1.0 + 0.2 / (1.0 + passages[id].age as f64 / 30.0);
            let score = score * bonus;
            Hit { score, id }
        })
        .collect();
    results.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.id.cmp(&b.id)));

    let mut taken: HashMap<usize, usize> = HashMap::new();
    results.retain(|result| {
        let count = taken.entry(passages[result.id].document).or_default();
        *count += 1;
        *count <= PASSAGES_FOR_EACH
    });
    results.truncate(CANDIDATES);
    results
}

/// The cosine of the angle between two vectors.
fn similarity(a: &Passage, b: &Passage) -> f64 {
    let total: f32 = a.vector.iter().zip(&b.vector).map(|(a, b)| a * b).sum();
    total as f64 / (a.length * b.length)
}

/// Picks results that fit well and are not close to those picked before.
fn diversify(results: &[Hit], passages: &[Passage]) -> Vec<usize> {
    let highest = results[0].score;
    // Each result with its highest similarity to a picked one.
    let mut left: Vec<(Hit, f64)> = results.iter().map(|result| (*result, 0.0)).collect();
    let mut picked = Vec::with_capacity(PICKS);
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
        for (result, closest) in &mut left {
            *closest = closest.max(similarity(&passages[chosen.id], &passages[result.id]));
        }
    }
    picked
}

/// The mean similarity of all pairs in a list.
fn repetition(ids: &[usize], passages: &[Passage]) -> f64 {
    let mut total = 0.0;
    let mut pairs = 0;
    for (i, a) in ids.iter().enumerate() {
        for b in &ids[..i] {
            total += similarity(&passages[*a], &passages[*b]);
            pairs += 1;
        }
    }
    total / pairs as f64
}

/// Results of one search: most are about the topic. Each passage comes once.
fn make_results(topic: usize, count: usize, rng: &mut Rng) -> Vec<usize> {
    let mut seen = HashSet::new();
    let mut results = Vec::with_capacity(RESULTS);
    while results.len() < RESULTS {
        let mut id = rng.below(count);
        if rng.below(4) > 0 {
            id = id / TOPICS * TOPICS + topic;
        }
        if id < count && seen.insert(id) {
            results.push(id);
        }
    }
    results
}

fn make_passages(count: usize, dim: usize, rng: &mut Rng) -> Vec<Passage> {
    let topics: Vec<i64> = (0..TOPICS * dim).map(|_| rng.step(60)).collect();
    (0..count)
        .map(|id| {
            let topic = &topics[id % TOPICS * dim..][..dim];
            let values: Vec<i64> = topic.iter().map(|value| value + rng.step(60)).collect();
            let squares: i64 = values.iter().map(|value| value * value).sum();
            Passage {
                document: rng.below(count / 5),
                age: rng.below(1000),
                vector: values.iter().map(|value| *value as f32).collect(),
                length: (squares as f64).sqrt(),
            }
        })
        .collect()
}

fn main() {
    let mut args = std::env::args().skip(1).map(|arg| arg.parse().unwrap());
    let count: usize = args.next().unwrap();
    let dim: usize = args.next().unwrap();
    let question_count: usize = args.next().unwrap();
    let mut rng = Rng { state: 8701 };
    let passages = make_passages(count, dim, &mut rng);

    let mut fused_repetition = 0.0;
    let mut picked_repetition = 0.0;
    let mut results = 0;
    let mut sum = 0.0;
    let mut checksum = 0;
    for _ in 0..question_count {
        let topic = rng.below(TOPICS);
        let keyword = make_results(topic, count, &mut rng);
        let vector = make_results(topic, count, &mut rng);
        let fused = fuse(&keyword, &vector, &passages);
        let picked = diversify(&fused, &passages);
        let first: Vec<usize> = fused.iter().take(PICKS).map(|result| result.id).collect();
        fused_repetition += repetition(&first, &passages);
        picked_repetition += repetition(&picked, &passages);
        results += fused.len();
        for result in &fused {
            sum += result.score;
        }
        for id in &picked {
            checksum = (checksum * 31 + id) % 1000000007;
        }
    }
    let questions = question_count as f64;
    println!(
        "rank_fusion passages={count} questions={question_count} results={results} sum={sum:.4} repetition={:.4} picked={:.4} checksum={checksum}",
        fused_repetition / questions,
        picked_repetition / questions
    );
}

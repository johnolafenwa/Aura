//! Builds a layered graph of close vectors (HNSW) and finds the nearest ones for each
//! question with a walk through the graph.
//!
//! Each vector is linked to close vectors that lie in different directions. The upper
//! layers hold fewer vectors, so a walk starts with long steps. The answers are compared
//! with an exact search. Numbers have 8 bits, the lowest layer is one list with
//! the same space for each vector, and a list of marks shows what a walk has seen.
use std::cmp::Reverse;
use std::collections::BinaryHeap;

const TOP: usize = 10;
/// Links of a vector in the upper layers. The lowest layer has twice as many.
const LINKS: usize = 12;
/// How many close vectors a walk keeps while it builds the graph.
const BUILD_WIDTH: usize = 60;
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

/// Space for the links of a vector in the lowest layer, with one more before a trim.
const SPACE: usize = 2 * LINKS + 1;

/// A vector and its distance from the one that is looked for.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Near {
    far: i32,
    id: u32,
}

struct Graph<'a, D> {
    dim: usize,
    vectors: &'a [i8],
    distance: D,
    /// The links in the lowest layer and how many each vector has.
    links: Vec<[u32; SPACE]>,
    counts: Vec<u32>,
    /// The links in the layers above it.
    upper: Vec<Vec<Vec<u32>>>,
    top: usize,
    entry: u32,
}

/// Lists that every walk uses again.
#[derive(Default)]
struct Walk {
    /// The number of the last walk that saw each vector.
    seen: Vec<u32>,
    number: u32,
    waiting: BinaryHeap<Reverse<Near>>,
    best: Vec<Near>,
}

/// The totals that the program prints.
#[derive(Default)]
struct Totals {
    layers: usize,
    links: u32,
    found: usize,
    sum: i64,
    checksum: u64,
}

impl<'a, D: Fn(&[i8], &[i8]) -> i32> Graph<'a, D> {
    #[inline(always)]
    fn vector(&self, id: u32) -> &'a [i8] {
        &self.vectors[id as usize * self.dim..][..self.dim]
    }

    #[inline(always)]
    fn near(&self, id: u32, vector: &[i8]) -> Near {
        let far = (self.distance)(self.vector(id), vector);
        Near { far, id }
    }

    #[inline(always)]
    fn links(&self, id: u32, layer: usize) -> &[u32] {
        if layer == 0 {
            &self.links[id as usize][..self.counts[id as usize] as usize]
        } else {
            &self.upper[id as usize][layer - 1]
        }
    }

    fn link(&mut self, id: u32, other: u32, layer: usize) {
        if layer == 0 {
            let count = &mut self.counts[id as usize];
            self.links[id as usize][*count as usize] = other;
            *count += 1;
        } else {
            self.upper[id as usize][layer - 1].push(other);
        }
    }

    /// Adds the next vector, which has this many layers above the lowest.
    #[inline(always)]
    fn add(&mut self, id: u32, height: usize, walk: &mut Walk, chosen: &mut Vec<Near>) {
        self.links.push([0; SPACE]);
        self.counts.push(0);
        self.upper.push(vec![Vec::new(); height]);
        if id == 0 {
            self.top = height;
            return;
        }
        let vector = self.vector(id);
        let mut start = self.descend(vector, height);
        let mut trimmed = Vec::new();
        for layer in (0..=height.min(self.top)).rev() {
            self.walk(vector, start, BUILD_WIDTH, layer, walk);
            self.choose(&walk.best, LINKS, chosen);
            for near in &*chosen {
                self.link(id, near.id, layer);
                self.link(near.id, id, layer);
                self.trim(near.id, layer, &mut trimmed);
            }
            start = walk.best[0];
        }
        if height > self.top {
            self.top = height;
            self.entry = id;
        }
    }

    /// Drops links of a vector that has too many.
    #[inline(always)]
    fn trim(&mut self, id: u32, layer: usize, kept: &mut Vec<Near>) {
        let limit = if layer == 0 { 2 * LINKS } else { LINKS };
        let links = self.links(id, layer);
        if links.len() <= limit {
            return;
        }
        let vector = self.vector(id);
        let mut linked = [Near { far: 0, id: 0 }; SPACE];
        for (near, other) in linked.iter_mut().zip(links) {
            *near = self.near(*other, vector);
        }
        let linked = &mut linked[..links.len()];
        linked.sort_unstable();
        self.choose(linked, limit, kept);
        let ids = kept.iter().map(|near| near.id);
        if layer == 0 {
            self.counts[id as usize] = kept.len() as u32;
            for (link, other) in self.links[id as usize].iter_mut().zip(ids) {
                *link = other;
            }
        } else {
            let links = &mut self.upper[id as usize][layer - 1];
            links.clear();
            links.extend(ids);
        }
    }

    /// Goes from the top to the layer above this one, always to the closest neighbor.
    #[inline(always)]
    fn descend(&self, vector: &[i8], height: usize) -> Near {
        let mut best = self.near(self.entry, vector);
        for layer in (height + 1..=self.top).rev() {
            loop {
                let before = best;
                for id in self.links(best.id, layer) {
                    best = best.min(self.near(*id, vector));
                }
                if best == before {
                    break;
                }
            }
        }
        best
    }

    /// Follows links from close vectors until none of them can improve the result.
    /// Leaves the closest vectors in walk.best, best first.
    #[inline(always)]
    fn walk(&self, vector: &[i8], start: Near, width: usize, layer: usize, walk: &mut Walk) {
        let Walk {
            seen,
            number,
            waiting,
            best,
        } = walk;
        *number += 1;
        seen[start.id as usize] = *number;
        waiting.clear();
        waiting.push(Reverse(start));
        best.clear();
        best.push(start);
        while let Some(Reverse(near)) = waiting.pop() {
            if best.len() == width && near > best[width - 1] {
                break;
            }
            for id in self.links(near.id, layer) {
                if seen[*id as usize] == *number {
                    continue;
                }
                seen[*id as usize] = *number;
                let next = self.near(*id, vector);
                if best.len() < width || next < best[width - 1] {
                    waiting.push(Reverse(next));
                    offer(best, width, next);
                }
            }
        }
    }

    /// Picks close vectors, but skips those that are closer to a picked one.
    #[inline(always)]
    fn choose(&self, nearest: &[Near], limit: usize, chosen: &mut Vec<Near>) {
        chosen.clear();
        for near in nearest {
            if chosen.len() == limit {
                break;
            }
            let vector = self.vector(near.id);
            let is_far = |other: &Near| self.near(other.id, vector).far >= near.far;
            if chosen.iter().all(is_far) {
                chosen.push(*near);
            }
        }
    }
}

/// Keeps the closest vectors in order.
#[inline]
fn offer(best: &mut Vec<Near>, limit: usize, near: Near) {
    if best.len() == limit {
        if near >= best[limit - 1] {
            return;
        }
        best.pop();
    }
    let place = best.partition_point(|other| *other <= near);
    best.insert(place, near);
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
fn search_with(
    vectors: &[i8],
    heights: &[usize],
    questions: &[i8],
    dim: usize,
    width: usize,
    distance: impl Fn(&[i8], &[i8]) -> i32,
) -> Totals {
    let count = heights.len();
    let mut graph = Graph {
        dim,
        vectors,
        distance,
        links: Vec::with_capacity(count),
        counts: Vec::with_capacity(count),
        upper: Vec::with_capacity(count),
        top: 0,
        entry: 0,
    };
    let mut walk = Walk {
        seen: vec![0; count],
        ..Walk::default()
    };
    let mut chosen = Vec::with_capacity(LINKS);
    for (id, height) in heights.iter().enumerate() {
        graph.add(id as u32, *height, &mut walk, &mut chosen);
    }
    let mut totals = Totals {
        layers: graph.top + 1,
        links: graph.counts.iter().sum(),
        ..Totals::default()
    };
    let mut exact = Vec::with_capacity(TOP + 1);
    for (i, question) in questions.chunks_exact(dim).enumerate() {
        let start = graph.descend(question, 0);
        graph.walk(question, start, width, 0, &mut walk);
        let best = &walk.best[..TOP.min(walk.best.len())];
        for near in best {
            totals.sum += near.far as i64;
            totals.checksum = (totals.checksum * 31 + near.id as u64) % 1000000007;
        }
        if i.is_multiple_of(10) {
            exact.clear();
            for id in 0..count as u32 {
                offer(&mut exact, TOP, graph.near(id, question));
            }
            totals.found += best.iter().filter(|near| exact.contains(near)).count();
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn search_avx2(
    vectors: &[i8],
    heights: &[usize],
    questions: &[i8],
    dim: usize,
    width: usize,
) -> Totals {
    search_with(vectors, heights, questions, dim, width, |a, b| {
        distance_avx2(a, b)
    })
}

fn search(vectors: &[i8], heights: &[usize], questions: &[i8], dim: usize, width: usize) -> Totals {
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") {
        // SAFETY: The processor has AVX2, as checked above.
        return unsafe { search_avx2(vectors, heights, questions, dim, width) };
    }
    search_with(vectors, heights, questions, dim, width, distance)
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
    let width: usize = args.next().unwrap();
    let question_count: usize = args.next().unwrap();
    let mut rng = Rng { state: 8301 };
    let topics: Vec<i64> = (0..TOPICS * dim).map(|_| rng.step(60)).collect();
    let vectors = make_vectors(count, dim, &topics, &mut rng);
    let questions = make_vectors(question_count, dim, &topics, &mut rng);
    let mut heights = Vec::with_capacity(count);
    for _ in 0..count {
        let mut height = 0;
        while rng.next() % LINKS as i64 == 0 {
            height += 1;
        }
        heights.push(height);
    }
    let Totals {
        layers,
        links,
        found,
        sum,
        checksum,
    } = search(&vectors, &heights, &questions, dim, width);
    let recall = found as f64 / (question_count.div_ceil(10) * TOP) as f64;
    println!(
        "hnsw_search vectors={count} layers={layers} links={links} questions={question_count} recall={recall:.4} sum={sum} checksum={checksum}"
    );
}

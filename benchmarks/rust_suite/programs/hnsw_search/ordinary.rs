//! Builds a layered graph of close vectors (HNSW) and finds the nearest ones for each
//! question with a walk through the graph.
//!
//! Each vector is linked to close vectors that lie in different directions. The upper
//! layers hold fewer vectors, so a walk starts with long steps. The answers are compared
//! with an exact search. The numbers are whole, as in vectors stored with 8 bits.
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};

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

/// A vector and its distance from the one that is looked for.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Near {
    far: i64,
    id: usize,
}

struct Graph {
    dim: usize,
    vectors: Vec<f32>,
    /// The links of each vector in each of its layers.
    links: Vec<Vec<Vec<usize>>>,
    top: usize,
    entry: usize,
}

impl Graph {
    fn vector(&self, id: usize) -> &[f32] {
        &self.vectors[id * self.dim..][..self.dim]
    }

    fn near(&self, id: usize, vector: &[f32]) -> Near {
        let far = distance(self.vector(id), vector);
        Near { far, id }
    }

    /// Adds the next vector, which has this many layers above the lowest.
    fn add(&mut self, id: usize, height: usize) {
        self.links.push(vec![Vec::new(); height + 1]);
        if id == 0 {
            self.top = height;
            return;
        }
        let vector = self.vector(id).to_vec();
        let mut start = self.descend(&vector, height);
        for layer in (0..=height.min(self.top)).rev() {
            let nearest = self.walk(&vector, start, BUILD_WIDTH, layer);
            for near in self.choose(&nearest, LINKS) {
                self.links[id][layer].push(near.id);
                self.links[near.id][layer].push(id);
                self.trim(near.id, layer);
            }
            start = nearest[0];
        }
        if height > self.top {
            self.top = height;
            self.entry = id;
        }
    }

    /// Drops links of a vector that has too many.
    fn trim(&mut self, id: usize, layer: usize) {
        let limit = if layer == 0 { 2 * LINKS } else { LINKS };
        let links = &self.links[id][layer];
        if links.len() <= limit {
            return;
        }
        let vector = self.vector(id);
        let mut linked: Vec<Near> = links.iter().map(|&id| self.near(id, vector)).collect();
        linked.sort_unstable();
        let kept = self.choose(&linked, limit);
        self.links[id][layer] = kept.iter().map(|near| near.id).collect();
    }

    /// Goes from the top to the layer above this one, always to the closest neighbor.
    fn descend(&self, vector: &[f32], height: usize) -> Near {
        let mut best = self.near(self.entry, vector);
        for layer in (height + 1..=self.top).rev() {
            loop {
                let links = &self.links[best.id][layer];
                let closest = links.iter().map(|&id| self.near(id, vector)).min();
                match closest {
                    Some(near) if near < best => best = near,
                    _ => break,
                }
            }
        }
        best
    }

    /// Follows links from close vectors until none of them can improve the result.
    /// Gives the closest vectors, best first.
    fn walk(&self, vector: &[f32], start: Near, width: usize, layer: usize) -> Vec<Near> {
        let mut seen = HashSet::from([start.id]);
        let mut waiting = BinaryHeap::from([Reverse(start)]);
        let mut best = vec![start];
        while let Some(Reverse(near)) = waiting.pop() {
            if best.len() == width && near > best[width - 1] {
                break;
            }
            for &id in &self.links[near.id][layer] {
                if !seen.insert(id) {
                    continue;
                }
                let next = self.near(id, vector);
                if best.len() < width || next < best[width - 1] {
                    waiting.push(Reverse(next));
                    offer(&mut best, width, next);
                }
            }
        }
        best
    }

    /// Picks close vectors, but skips those that are closer to a picked one.
    fn choose(&self, nearest: &[Near], limit: usize) -> Vec<Near> {
        let mut chosen: Vec<Near> = Vec::with_capacity(limit);
        for near in nearest {
            if chosen.len() == limit {
                break;
            }
            let vector = self.vector(near.id);
            if chosen
                .iter()
                .all(|other| self.near(other.id, vector).far >= near.far)
            {
                chosen.push(*near);
            }
        }
        chosen
    }
}

/// Keeps the closest vectors in order.
fn offer(best: &mut Vec<Near>, limit: usize, near: Near) {
    if best.len() == limit && near >= best[limit - 1] {
        return;
    }
    let place = best.partition_point(|other| *other <= near);
    best.insert(place, near);
    best.truncate(limit);
}

/// The squared distance between two vectors.
fn distance(a: &[f32], b: &[f32]) -> i64 {
    let total: f32 = a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum();
    total as i64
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
    let width: usize = args.next().unwrap();
    let question_count: usize = args.next().unwrap();
    let mut rng = Rng { state: 8301 };
    let topics: Vec<i64> = (0..TOPICS * dim).map(|_| rng.step(60)).collect();
    let vectors = make_vectors(count, dim, &topics, &mut rng);
    let questions = make_vectors(question_count, dim, &topics, &mut rng);
    let mut graph = Graph {
        dim,
        vectors,
        links: Vec::new(),
        top: 0,
        entry: 0,
    };
    for id in 0..count {
        let mut height = 0;
        while rng.next() % LINKS as i64 == 0 {
            height += 1;
        }
        graph.add(id, height);
    }
    let link_count: usize = graph.links.iter().map(|layers| layers[0].len()).sum();
    let mut found = 0;
    let mut sum = 0;
    let mut checksum = 0;
    for (i, question) in questions.chunks_exact(dim).enumerate() {
        let start = graph.descend(question, 0);
        let mut best = graph.walk(question, start, width, 0);
        best.truncate(TOP);
        for near in &best {
            sum += near.far;
            checksum = (checksum * 31 + near.id) % 1000000007;
        }
        if i.is_multiple_of(10) {
            let mut exact = Vec::with_capacity(TOP + 1);
            for id in 0..count {
                offer(&mut exact, TOP, graph.near(id, question));
            }
            found += best.iter().filter(|near| exact.contains(near)).count();
        }
    }
    let recall = found as f64 / (question_count.div_ceil(10) * TOP) as f64;
    println!(
        "hnsw_search vectors={count} layers={} links={link_count} questions={question_count} recall={recall:.4} sum={sum} checksum={checksum}",
        graph.top + 1
    );
}

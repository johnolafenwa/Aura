//! Walks a graph with a set of visited nodes kept in an object.
use std::collections::HashSet;

struct Walker {
    edges: Vec<Vec<i64>>,
    visited: HashSet<i64>,
    order: Vec<i64>,
}

impl Walker {
    fn walk(&mut self, start: i64) {
        let mut waiting = vec![start];
        while let Some(node) = waiting.pop() {
            if self.visited.contains(&node) {
                continue;
            }
            self.visited.insert(node);
            self.order.push(node);
            for &other in &self.edges[node as usize] {
                if !self.visited.contains(&other) {
                    waiting.push(other);
                }
            }
        }
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 109;
    let mut edges = Vec::new();
    for _ in 0..n {
        let mut out = Vec::new();
        for _ in 0..3 {
            seed = step(seed);
            out.push(seed % n);
        }
        edges.push(out);
    }
    let mut walker = Walker {
        edges,
        visited: HashSet::new(),
        order: Vec::new(),
    };
    walker.walk(0);
    let mut check = 0;
    for node in &walker.order {
        check = (check * 31 + node) % 1000000007;
    }
    println!(
        "set_graph_walk n={n} reached={} check={check}",
        walker.visited.len()
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

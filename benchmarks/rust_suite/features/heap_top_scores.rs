//! Keeps the ten best scores of each row, as beam search does.
use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;

#[derive(PartialEq)]
struct Scored(f64, i64);

impl Eq for Scored {}

impl PartialOrd for Scored {
    fn partial_cmp(&self, other: &Scored) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Scored {
    fn cmp(&self, other: &Scored) -> Ordering {
        self.0.total_cmp(&other.0).then(self.1.cmp(&other.1))
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 11;
    let mut check = 0;
    let mut total = 0.0;
    for row in 0..n {
        let mut best = BinaryHeap::new();
        for token in 0..128 {
            seed = step(seed);
            best.push(Reverse(Scored((seed % 100000) as f64 / 8.0, token)));
            if best.len() > 10 {
                best.pop();
            }
        }
        for Reverse(Scored(score, token)) in best.into_sorted_vec().into_iter().rev() {
            total += score;
            check += token * (row % 7);
        }
    }
    println!("heap_top_scores n={n} total={total:.3} check={check}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

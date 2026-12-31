//! Finds shortest paths with a heap of small copied values.
use std::cmp::Reverse;
use std::collections::BinaryHeap;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Stop {
    distance: i64,
    at: i64,
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 7;
    let mut edges: Vec<Vec<(i64, i64)>> = vec![Vec::new(); n as usize];
    for list in &mut edges {
        for _ in 0..4 {
            seed = step(seed);
            list.push((seed % n, seed / 16 % 100 + 1));
        }
    }
    let mut best = vec![1000000000000i64; n as usize];
    best[0] = 0;
    let mut heap = BinaryHeap::new();
    heap.push(Reverse(Stop { distance: 0, at: 0 }));
    while let Some(Reverse(Stop { distance, at })) = heap.pop() {
        if distance > best[at as usize] {
            continue;
        }
        for &(target, cost) in &edges[at as usize] {
            let there = distance + cost;
            if there < best[target as usize] {
                best[target as usize] = there;
                heap.push(Reverse(Stop {
                    distance: there,
                    at: target,
                }));
            }
        }
    }
    let mut reached = 0;
    let mut total = 0;
    for distance in best {
        if distance < 1000000000000 {
            reached += 1;
            total += distance;
        }
    }
    println!("heap_of_copies n={n} reached={reached} total={total}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

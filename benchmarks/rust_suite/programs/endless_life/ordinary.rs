//! Conway's game of life on a board without edges: only living cells are stored.
use std::collections::{HashMap, HashSet};

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn step(living: &HashSet<(i64, i64)>) -> HashSet<(i64, i64)> {
    let mut neighbors: HashMap<(i64, i64), i64> = HashMap::new();
    for &(x, y) in living {
        for dx in -1..2 {
            for dy in -1..2 {
                if dx == 0 && dy == 0 {
                    continue;
                }
                *neighbors.entry((x + dx, y + dy)).or_insert(0) += 1;
            }
        }
    }
    let mut next = HashSet::new();
    for (cell, count) in neighbors {
        if count == 3 || (count == 2 && living.contains(&cell)) {
            next.insert(cell);
        }
    }
    next
}

fn main() {
    let size: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let steps: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 193 };
    let mut living = HashSet::new();
    for x in 0..size {
        for y in 0..size {
            if rng.next() % 3 == 0 {
                living.insert((x, y));
            }
        }
    }
    let mut most = living.len();
    for _ in 0..steps {
        living = step(&living);
        most = most.max(living.len());
    }
    let mut left = 0;
    let mut right = 0;
    let mut sum = 0;
    for &(x, y) in &living {
        left = left.min(x);
        right = right.max(x);
        sum += (x * 31 + y) * (x * 31 + y) % 1000003;
    }
    println!(
        "endless_life size={size} steps={steps} living={} most={most} from={left} to={right} sum={sum}",
        living.len()
    );
}

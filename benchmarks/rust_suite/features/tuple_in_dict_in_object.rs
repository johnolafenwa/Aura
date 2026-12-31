//! An object keeps a dictionary of (first seen, times seen) pairs.
use std::collections::HashMap;

struct Tracker {
    seen: HashMap<i64, (i64, i64)>,
    clock: i64,
}

impl Tracker {
    fn visit(&mut self, page: i64) {
        self.clock += 1;
        match self.seen.get(&page).copied() {
            Some(pair) => self.seen.insert(page, (pair.0, pair.1 + 1)),
            None => self.seen.insert(page, (self.clock, 1)),
        };
    }

    fn score(&self, page: i64) -> i64 {
        match self.seen.get(&page) {
            Some(pair) => pair.0 % 10 + pair.1,
            None => 0,
        }
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let pages = n / 4 + 1;
    let mut seed = 37;
    let mut tracker = Tracker {
        seen: HashMap::new(),
        clock: 0,
    };
    for _ in 0..n {
        seed = step(seed);
        tracker.visit(seed % pages);
    }
    let total: i64 = (0..pages).map(|page| tracker.score(page)).sum();
    println!(
        "tuple_in_dict_in_object n={n} pages={} total={total}",
        tracker.seen.len()
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

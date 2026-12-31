//! Counts numbers in a dictionary that is a field of an object.
use std::collections::HashMap;

struct Counter {
    counts: HashMap<i64, i64>,
    total: i64,
}

impl Counter {
    fn add(&mut self, key: i64) {
        self.total += 1;
        *self.counts.entry(key).or_insert(0) += 1;
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 43;
    let mut counter = Counter {
        counts: HashMap::new(),
        total: 0,
    };
    for _ in 0..n {
        seed = step(seed);
        counter.add(seed % (n / 6 + 1));
    }
    let most = counter.counts.values().copied().max().unwrap_or(0);
    println!(
        "dict_counter_object n={n} keys={} most={most} total={}",
        counter.counts.len(),
        counter.total
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

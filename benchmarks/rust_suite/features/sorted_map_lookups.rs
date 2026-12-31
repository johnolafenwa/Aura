//! Fills an ordered map and asks for the nearest keys.
use std::collections::BTreeMap;

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 13;
    let mut prices = BTreeMap::new();
    for i in 0..n {
        seed = step(seed);
        prices.insert(seed % 1000000, (i % 100) as f64);
    }
    let mut found = 0;
    let mut total = 0.0;
    for _ in 0..n {
        seed = step(seed);
        match prices.range(..=seed % 1000000).next_back() {
            Some((key, price)) => {
                found += key % 10;
                total += price;
            }
            None => found += 1,
        }
    }
    println!(
        "sorted_map_lookups n={n} size={} found={found} total={total:.1}",
        prices.len()
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

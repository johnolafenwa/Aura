//! Records which tags each item has in a dictionary of sets.
use std::collections::{HashMap, HashSet};

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let items = n / 20 + 1;
    let mut seed = 107;
    let mut tags: HashMap<i64, HashSet<i64>> = HashMap::new();
    for _ in 0..n {
        seed = step(seed);
        tags.entry(seed % items)
            .or_default()
            .insert(seed / 2048 % 40);
    }
    let mut total = 0;
    let mut shared = 0;
    for item in 1..items {
        if let (Some(now), Some(before)) = (tags.get(&item), tags.get(&(item - 1))) {
            total += now.len();
            for tag in now {
                if before.contains(tag) {
                    shared += 1;
                }
            }
        }
    }
    println!(
        "set_in_dict n={n} items={} total={total} shared={shared}",
        tags.len()
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

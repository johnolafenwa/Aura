//! Builds two dictionaries with comprehensions and merges them.
use std::collections::HashMap;

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut merged: HashMap<i64, i64> = (0..n).map(|i| (i, i * i % 1000)).collect();
    let extra: HashMap<i64, i64> = (0..n)
        .filter(|i| i % 3 != 0)
        .map(|i| (i * 2, i % 77))
        .collect();
    merged.extend(extra);
    let total: i64 = merged.values().sum();
    let big: Vec<i64> = merged
        .iter()
        .filter(|(_, &value)| value > 500)
        .map(|(&key, _)| key)
        .collect();
    println!(
        "dict_comprehension_merge n={n} keys={} total={total} big={} last={}",
        merged.len(),
        big.len(),
        big.iter().sum::<i64>()
    );
}

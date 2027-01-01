//! Counts pairs of numbers in a dictionary of dictionaries.
use std::collections::HashMap;

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let outer = n / 100 + 1;
    let mut seed = 67;
    let mut table: HashMap<i64, HashMap<i64, i64>> = HashMap::new();
    for _ in 0..n {
        seed = step(seed);
        let a = seed % outer;
        let b = seed / 1024 % 64;
        let row = table.entry(a).or_default();
        *row.entry(b).or_insert(0) += 1;
    }
    let mut pairs = 0;
    let mut most = 0;
    for row in table.values() {
        pairs += row.len();
        for &count in row.values() {
            most = most.max(count);
        }
    }
    println!(
        "dict_of_dicts n={n} rows={} pairs={pairs} most={most}",
        table.len()
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

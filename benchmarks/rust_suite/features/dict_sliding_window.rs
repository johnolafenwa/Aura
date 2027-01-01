//! Keeps only the newest entries of a dictionary by removing old ones.
use std::collections::HashMap;

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let window = n / 10 + 1;
    let mut live: HashMap<i64, i64> = HashMap::new();
    let mut seed = 73;
    let mut removed = 0;
    let mut peak = 0;
    for i in 0..n {
        seed = step(seed);
        live.insert(i, seed % 1000);
        if i >= window {
            if let Some(value) = live.remove(&(i - window)) {
                removed += value;
            }
        }
        peak = peak.max(live.len());
    }
    let left: i64 = live.values().sum();
    println!("dict_sliding_window n={n} removed={removed} left={left} peak={peak}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

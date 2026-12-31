//! Sorts the entries of a dictionary by value with a key function.
use std::collections::HashMap;

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 101;
    let mut votes: HashMap<i64, i64> = HashMap::new();
    for _ in 0..n {
        seed = step(seed);
        *votes.entry(seed % (n / 2 + 1)).or_insert(0) += 1;
    }
    let mut ranked: Vec<(i64, i64)> = votes.into_iter().collect();
    ranked.sort_by_key(|&(key, count)| (-count, key));
    let mut check = 0;
    for (place, (key, count)) in ranked.iter().enumerate() {
        check = (check * 31 + key * count + place as i64 + 1) % 1000000007;
    }
    println!(
        "dict_items_sorted n={n} keys={} best={} check={check}",
        ranked.len(),
        ranked[0].0
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

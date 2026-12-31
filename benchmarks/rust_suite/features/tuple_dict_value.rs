//! Keeps a (count, total) pair for each key of a dictionary.
use std::collections::HashMap;

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 11;
    let mut table: HashMap<i64, (i64, i64)> = HashMap::new();
    for _ in 0..n {
        seed = step(seed);
        let key = seed % (n / 8 + 1);
        if table.contains_key(&key) {
            let (count, total) = table[&key];
            table.insert(key, (count + 1, total + seed % 1000));
        } else {
            table.insert(key, (1, seed % 1000));
        }
    }
    let mut most = 0;
    let mut sum = 0;
    for (key, pair) in &table {
        most = most.max(pair.0);
        sum += pair.1 * (key % 7 + 1);
    }
    println!(
        "tuple_dict_value n={n} keys={} most={most} sum={sum}",
        table.len()
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

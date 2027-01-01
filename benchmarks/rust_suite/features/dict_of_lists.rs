//! Groups numbers into a dictionary of lists.
use std::collections::HashMap;

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 47;
    let mut groups: HashMap<i64, Vec<i64>> = HashMap::new();
    for _ in 0..n {
        seed = step(seed);
        let key = seed % (n / 16 + 1);
        match groups.get_mut(&key) {
            Some(items) => items.push(seed % 1000),
            None => {
                groups.insert(key, vec![seed % 1000]);
            }
        }
    }
    let mut longest = 0;
    let mut total = 0;
    for key in 0..n / 16 + 1 {
        if let Some(items) = groups.get(&key) {
            longest = longest.max(items.len());
            for item in items {
                total += item * (key % 3 + 1);
            }
        }
    }
    println!(
        "dict_of_lists n={n} groups={} longest={longest} total={total}",
        groups.len()
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

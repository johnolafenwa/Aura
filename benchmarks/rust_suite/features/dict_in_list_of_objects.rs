//! Spreads keys over shards, each an object with its own dictionary.
use std::collections::HashMap;

struct Shard {
    values: HashMap<i64, i64>,
    writes: i64,
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut shards: Vec<Shard> = Vec::new();
    for _ in 0..16 {
        shards.push(Shard {
            values: HashMap::new(),
            writes: 0,
        });
    }
    let mut seed = 71;
    for _ in 0..n {
        seed = step(seed);
        let shard = &mut shards[(seed % 16) as usize];
        shard.values.insert(seed % (n / 2 + 1), seed % 100);
        shard.writes += 1;
    }
    let mut keys = 0;
    let mut total = 0;
    for shard in &shards {
        keys += shard.values.len();
        for value in shard.values.values() {
            total += value * (shard.writes % 3 + 1);
        }
    }
    println!("dict_in_list_of_objects n={n} keys={keys} total={total}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

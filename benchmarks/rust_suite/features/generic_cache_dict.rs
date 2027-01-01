//! Keeps recent results in a generic cache with a limit.
use std::collections::HashMap;
use std::hash::Hash;

struct Cache<K, V> {
    values: HashMap<K, V>,
    limit: usize,
    hits: i64,
}

impl<K: Eq + Hash, V> Cache<K, V> {
    fn put(&mut self, key: K, value: V) {
        if self.values.len() >= self.limit {
            self.values.clear();
        }
        self.values.insert(key, value);
    }

    fn has(&mut self, key: &K) -> bool {
        let found = self.values.contains_key(key);
        if found {
            self.hits += 1;
        }
        found
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut squares = Cache {
        values: HashMap::new(),
        limit: 5000,
        hits: 0,
    };
    let mut names = Cache {
        values: HashMap::new(),
        limit: 1000,
        hits: 0,
    };
    let mut seed = 19;
    for _ in 0..n {
        seed = step(seed);
        let key = seed % 10000;
        if !squares.has(&key) {
            squares.put(key, key * key);
        }
        if key < 2000 && !names.has(&key) {
            names.put(key, format!("k{key}"));
        }
    }
    println!(
        "generic_cache_dict n={n} hits={},{} left={},{}",
        squares.hits,
        names.hits,
        squares.values.len(),
        names.values.len()
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

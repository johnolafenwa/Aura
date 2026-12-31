//! Stores numbers or nothing in a dictionary and reads them back.
use std::collections::HashMap;

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut table: HashMap<i64, Option<i64>> = HashMap::new();
    let mut seed = 97;
    for i in 0..n {
        seed = step(seed);
        table.insert(
            i,
            if seed % 4 == 0 {
                None
            } else {
                Some(seed % 1000)
            },
        );
    }
    let mut total = 0;
    let mut empty = 0;
    for i in 0..n {
        match table[&i] {
            None => empty += 1,
            Some(value) => total += value,
        }
    }
    println!("dict_optional_values n={n} total={total} empty={empty}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

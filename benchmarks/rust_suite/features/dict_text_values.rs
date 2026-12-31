//! Reads text values out of a dictionary with get.
use std::collections::HashMap;

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let names = n / 10 + 1;
    let mut table: HashMap<i64, String> = HashMap::new();
    for i in 0..names {
        table.insert(i, format!("name number {i}"));
    }
    let mut seed = 79;
    let mut letters = 0;
    let mut missing = 0;
    for _ in 0..n {
        seed = step(seed);
        match table.get(&(seed % (names + names / 4))) {
            Some(name) => letters += name.len(),
            None => missing += 1,
        }
    }
    println!("dict_text_values n={n} letters={letters} missing={missing}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

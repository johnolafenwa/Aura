//! Adds and removes members of one set over and over.
use std::collections::HashSet;

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 127;
    let mut members = HashSet::new();
    let mut joined = 0;
    let mut left = 0;
    for _ in 0..n {
        seed = step(seed);
        let person = seed % (n / 2 + 1);
        if members.contains(&person) {
            members.remove(&person);
            left += 1;
        } else {
            members.insert(person);
            joined += 1;
        }
    }
    println!(
        "set_discard_churn n={n} members={} joined={joined} left={left} total={}",
        members.len(),
        members.iter().sum::<i64>()
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

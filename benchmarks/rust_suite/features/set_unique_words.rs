//! Finds the different words of a text.
use std::collections::HashSet;

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 103;
    let mut parts = Vec::new();
    for _ in 0..n {
        seed = step(seed);
        parts.push(format!("w{}", seed % (n / 4 + 1)));
    }
    let text = parts.join(" ");
    let mut seen: HashSet<String> = HashSet::new();
    let mut repeats = 0;
    for word in text.split(' ') {
        if seen.contains(word) {
            repeats += 1;
        } else {
            seen.insert(word.to_string());
        }
    }
    println!(
        "set_unique_words n={n} words={} repeats={repeats}",
        seen.len()
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

//! Unpacks and makes tuples inside comprehensions.
use std::collections::HashMap;

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let marks: Vec<(i64, i64)> = (0..n).map(|i| (i % 100, i / 100)).collect();
    let swapped: Vec<(i64, i64)> = marks
        .iter()
        .filter(|(a, _)| *a > 10)
        .map(|&(a, b)| (b, a))
        .collect();
    let sums: HashMap<(i64, i64), i64> = marks.iter().map(|&(a, b)| ((a, b % 7), a + b)).collect();
    let total: i64 = swapped
        .iter()
        .map(|(a, b)| a * 2 + b)
        .collect::<Vec<i64>>()
        .iter()
        .sum();
    println!(
        "comprehension_tuples n={n} kept={} total={total} different={}",
        swapped.len(),
        sums.len()
    );
}

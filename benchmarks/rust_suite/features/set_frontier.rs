//! Grows a set of numbers in rounds, replacing the newest part each time.
use std::collections::HashSet;

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let limit = n * 4;
    let mut seen = HashSet::from([1]);
    let mut newest = HashSet::from([1]);
    let mut rounds = 0;
    while !newest.is_empty() {
        let mut found = HashSet::new();
        for value in &newest {
            for other in vec![value * 2, value + 3, value * 5 % limit] {
                if other < limit && !seen.contains(&other) {
                    found.insert(other);
                }
            }
        }
        for &value in &found {
            seen.insert(value);
        }
        newest = found;
        rounds += 1;
    }
    println!(
        "set_frontier n={n} seen={} rounds={rounds} total={}",
        seen.len(),
        seen.iter().sum::<i64>()
    );
}

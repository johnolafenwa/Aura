//! Finds the middle of a moving window with an ordered set.
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Entry {
    value: i64,
    at: i64,
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 19;
    let values: Vec<i64> = (0..n).map(|i| i * 7919 % 10007).collect();
    let mut window = BTreeSet::new();
    let mut total = 0;
    for i in 0..n {
        window.insert(Entry {
            value: values[i as usize],
            at: i,
        });
        if i >= 40 {
            window.remove(&Entry {
                value: values[(i - 40) as usize],
                at: i - 40,
            });
        }
        match window.range(Entry { value: 5000, at: 0 }..).next() {
            Some(entry) => total += entry.value + entry.at % 3,
            None => total += 1,
        }
        match window.last() {
            Some(entry) => total += entry.value,
            None => total += 1,
        }
        seed = step(seed);
    }
    println!(
        "sorted_set_window n={n} total={total} seed={seed} left={}",
        window.len()
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

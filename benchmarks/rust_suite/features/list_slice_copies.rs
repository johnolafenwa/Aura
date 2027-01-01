//! Passes short slices of a list to a function.
fn score(window: &[i64]) -> i64 {
    let mut best = 0;
    let mut run = 0;
    for &value in window {
        run = (run + value).max(0);
        best = best.max(run);
    }
    best
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 23;
    let mut values = Vec::new();
    for _ in 0..n + 16 {
        seed = step(seed);
        values.push(seed % 201 - 100);
    }
    let mut total = 0;
    for i in 0..n as usize {
        total += score(&values[i..i + 16].to_vec());
    }
    println!("list_slice_copies n={n} total={total}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

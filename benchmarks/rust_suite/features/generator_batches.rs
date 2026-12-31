//! Yields batches of numbers from a longer list.
fn batches(values: Vec<i64>, size: usize) -> impl Iterator<Item = Vec<i64>> {
    let mut start = 0;
    std::iter::from_fn(move || {
        if start >= values.len() {
            return None;
        }
        let end = (start + size).min(values.len());
        let batch = values[start..end].to_vec();
        start = end;
        Some(batch)
    })
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let values: Vec<i64> = (0..n).map(|i| i * 31 % 1009).collect();
    let mut count = 0;
    let mut best = 0;
    for batch in batches(values, 32) {
        count += 1;
        best = best.max(batch.iter().sum());
    }
    println!("generator_batches n={n} batches={count} best={best}");
}

//! Adds up a list of (count, weight) pairs.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 7;
    let mut rows: Vec<(i64, f64)> = Vec::new();
    for _ in 0..n {
        seed = step(seed);
        rows.push((seed % 100, (seed % 1000) as f64 / 8.0));
    }
    let mut count = 0;
    let mut weight = 0.0;
    for _ in 0..4 {
        for &(pieces, each) in &rows {
            count += pieces;
            weight += pieces as f64 * each;
        }
    }
    println!("tuple_list_mean n={n} count={count} weight={weight:.3}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

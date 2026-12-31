//! Chains filter and map on lists.
fn keeps(value: &i64) -> bool {
    value % 3 != 0
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 29;
    let mut values = Vec::new();
    for _ in 0..n {
        seed = step(seed);
        values.push(seed % 100000);
    }
    let limit = 60000;
    let first: Vec<i64> = values.iter().copied().filter(keeps).collect();
    let kept: Vec<i64> = first.into_iter().filter(|&value| value < limit).collect();
    let tripled: Vec<i64> = kept.iter().map(|value| value * 3 + 1).collect();
    let scaled: Vec<i64> = tripled.iter().map(|value| value % 1009).collect();
    println!(
        "list_filter_map n={n} kept={} total={} most={}",
        kept.len(),
        scaled.iter().sum::<i64>(),
        scaled.iter().max().unwrap()
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

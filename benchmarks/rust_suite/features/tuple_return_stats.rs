//! Returns three numbers at once from a function called in a loop.
fn stats(values: &[i64], start: usize) -> (i64, i64, i64) {
    let mut low = values[start];
    let mut high = low;
    let mut total = 0;
    for i in start..start + 8 {
        low = low.min(values[i]);
        high = high.max(values[i]);
        total += values[i];
    }
    (low, high, total)
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 17;
    let mut values = Vec::new();
    for _ in 0..n + 8 {
        seed = step(seed);
        values.push(seed % 10000);
    }
    let mut spread = 0;
    let mut sum = 0;
    for start in 0..n as usize {
        let (low, high, total) = stats(&values, start);
        spread += high - low;
        sum += total;
    }
    println!("tuple_return_stats n={n} spread={spread} sum={sum}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

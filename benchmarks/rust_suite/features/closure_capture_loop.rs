//! Passes lambdas that capture numbers to a counting function.
fn count_where(values: &[i64], keep: &dyn Fn(i64) -> bool) -> i64 {
    let mut total = 0;
    for &value in values {
        if keep(value) {
            total += 1;
        }
    }
    total
}

fn between(low: i64, high: i64) -> Box<dyn Fn(i64) -> bool> {
    Box::new(move |value| value >= low && value < high)
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 7;
    let mut values = Vec::new();
    for _ in 0..n {
        seed = step(seed);
        values.push(seed % 1000);
    }
    let mut total = 0;
    for i in 0..5 {
        let limit = i * 200;
        total += count_where(&values, &|value| value > limit) * (i + 1);
        total += count_where(&values, &between(limit, limit + 50));
    }
    println!("closure_capture_loop n={n} total={total}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

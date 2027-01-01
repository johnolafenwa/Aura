//! Passes maybe-missing numbers through several functions.
fn half(value: Option<i64>) -> Option<i64> {
    match value {
        Some(value) if value % 2 == 0 => Some(value / 2),
        _ => None,
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 7;
    let mut total = 0;
    let mut missing = 0;
    for _ in 0..n {
        seed = step(seed);
        let result = half(half(half(Some(seed % 1000))));
        if result.is_none() {
            missing += 1;
        }
        total += result.unwrap_or(0);
    }
    println!("optional_int_chain n={n} total={total} missing={missing}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

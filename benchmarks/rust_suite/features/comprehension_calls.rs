//! Calls functions and picks values inside a comprehension.
fn clamp(value: i64, low: i64, high: i64) -> i64 {
    low.max(high.min(value))
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let limited: Vec<i64> = (0..n).map(|i| clamp(i * 13 % 500, 100, 400)).collect();
    let signs: Vec<i64> = limited
        .iter()
        .map(|&value| if value > 250 { 1 } else { -1 })
        .collect();
    let mut balance = 0;
    for (value, sign) in limited.iter().zip(&signs) {
        balance += value * sign;
    }
    println!(
        "comprehension_calls n={n} total={} balance={balance}",
        limited.iter().sum::<i64>()
    );
}

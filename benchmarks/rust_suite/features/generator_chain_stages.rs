//! Feeds one generator into another, three stages long.
fn numbers(count: i64) -> impl Iterator<Item = i64> {
    (0..count).map(|i| i * 37 % 1001)
}

fn positive(source: impl Iterator<Item = i64>) -> impl Iterator<Item = i64> {
    source.filter(|value| value % 3 != 0)
}

fn running(source: impl Iterator<Item = i64>) -> impl Iterator<Item = i64> {
    source.scan(0, |total, value| {
        *total = (*total + value) % 100003;
        Some(*total)
    })
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut check = 0;
    for value in running(positive(numbers(n))) {
        check += value % 11;
    }
    println!("generator_chain_stages n={n} check={check}");
}

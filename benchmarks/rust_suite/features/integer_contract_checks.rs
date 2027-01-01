//! Runs functions with proved promises about their results.
fn share(total: i64, parts: i64) -> i64 {
    total / parts
}

fn largest(values: &[i64]) -> i64 {
    let mut best = values[0];
    for i in 0..values.len() {
        if values[i] > best {
            best = values[i];
        }
    }
    best
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let values: Vec<i64> = (0..64).map(|i| i * 7919 % 1000).collect();
    let mut total = 0;
    for i in 0..n {
        total += share(i % 100000, i % 9 + 1);
        if i % 16 == 0 {
            total += largest(std::hint::black_box(&values));
        }
    }
    println!("integer_contract_checks n={n} total={total}");
}

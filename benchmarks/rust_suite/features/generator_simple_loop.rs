//! Loops over numbers made by a generator.
fn collatz(start: i64) -> impl Iterator<Item = i64> {
    let mut value = start;
    std::iter::from_fn(move || {
        if value == 1 {
            return None;
        }
        let now = value;
        value = if value % 2 == 0 {
            value / 2
        } else {
            value * 3 + 1
        };
        Some(now)
    })
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut steps = 0;
    let mut total = 0;
    for start in 1..n / 100 + 2 {
        for value in collatz(start) {
            steps += 1;
            total += value % 1000;
        }
    }
    println!("generator_simple_loop n={n} steps={steps} total={total}");
}

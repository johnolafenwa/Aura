//! Splits numbers with a function that returns a pair or nothing.
fn split(value: i64) -> Option<(i64, i64)> {
    if value % 3 == 0 {
        return None;
    }
    Some((value / 100, value % 100))
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 31;
    let mut whole = 0;
    let mut rest = 0;
    let mut missing = 0;
    for _ in 0..n {
        seed = step(seed);
        match split(seed % 100000) {
            None => missing += 1,
            Some((high, low)) => {
                whole += high;
                rest += low;
            }
        }
    }
    println!("tuple_optional_result n={n} whole={whole} rest={rest} missing={missing}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

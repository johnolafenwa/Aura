//! Keeps running state inside a closure.
fn averager() -> Box<dyn FnMut(i64) -> i64> {
    let mut total = 0;
    let mut count = 0;
    Box::new(move |value| {
        total += value;
        count += 1;
        total / count
    })
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut average = averager();
    let mut seed = 13;
    let mut check = 0;
    for _ in 0..n {
        seed = step(seed);
        check += average(seed % 1000);
    }
    println!(
        "closure_mutable_state n={n} check={check} last={}",
        average(500)
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

//! Unwraps a generic reply type inside a loop.
enum Reply<T> {
    Value(T),
    Pending,
    Failed(#[allow(dead_code)] i64),
}

fn value_or<T>(reply: Reply<T>, fallback: T) -> T {
    match reply {
        Reply::Value(value) => value,
        Reply::Pending | Reply::Failed(_) => fallback,
    }
}

fn ask(seed: i64) -> Reply<i64> {
    if seed % 5 == 0 {
        return Reply::Pending;
    }
    if seed % 7 == 0 {
        return Reply::Failed(seed % 100);
    }
    Reply::Value(seed % 1000)
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 29;
    let mut total = 0;
    for _ in 0..n {
        seed = step(seed);
        total += value_or(ask(seed), -1);
    }
    println!("generic_result_wrapper n={n} total={total}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

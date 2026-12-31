//! Sorts out smaller and larger values with a generic pair.
#[derive(Clone, Copy)]
struct Pair<T> {
    low: T,
    high: T,
}

fn ordered<T: PartialOrd>(a: T, b: T) -> Pair<T> {
    if b < a {
        Pair { low: b, high: a }
    } else {
        Pair { low: a, high: b }
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 61;
    let mut pairs = Vec::new();
    let mut widths = 0.0;
    for _ in 0..n {
        seed = step(seed);
        pairs.push(ordered(seed % 1000, seed / 1000 % 1000));
        let real = ordered((seed % 10) as f64, (seed % 13) as f64);
        widths += real.high - real.low;
    }
    let mut low = 0;
    let mut high = 0;
    for pair in &pairs {
        low += pair.low;
        high += pair.high;
    }
    println!("generic_pair n={n} low={low} high={high} widths={widths:.1}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

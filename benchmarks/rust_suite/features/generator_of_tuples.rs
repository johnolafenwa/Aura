//! Yields pairs from a generator and unpacks them in the loop.
fn pairs(count: i64) -> impl Iterator<Item = (i64, f64)> {
    let mut seed = 7i64;
    (0..count).map(move |i| {
        seed = seed * 48271 % 2147483647;
        (i, (seed % 100) as f64)
    })
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut total = 0.0;
    let mut heavy = 0;
    for (i, weight) in pairs(n) {
        total += (i % 10) as f64 * weight;
        if weight > 90.0 {
            heavy += i;
        }
    }
    println!("generator_of_tuples n={n} total={total:.1} heavy={heavy}");
}

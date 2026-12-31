//! Chains lazy adapters on an endless generator.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let offset = n % 5;
    let picked = (0i64..)
        .map(|value| value * value % 1009 + offset)
        .filter(|value| value % 2 == 1);
    let mut total = 0;
    for value in picked.take(n as usize) {
        total += value;
    }
    println!("generator_adapters n={n} total={total}");
}

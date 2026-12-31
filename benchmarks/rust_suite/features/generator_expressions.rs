//! Reduces lists with generator expressions.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 11;
    let mut values = Vec::new();
    for _ in 0..n {
        seed = step(seed);
        values.push(seed % 10000);
    }
    let limit = 5000;
    let squares: i64 = values.iter().map(|value| value * value).sum();
    let top = values
        .iter()
        .filter(|&&value| value < limit)
        .map(|value| value % 997)
        .max()
        .unwrap();
    let has = values.iter().any(|&value| value == 10001);
    let small = values.iter().filter(|&&value| value < limit).count();
    println!("generator_expressions n={n} squares={squares} top={top} has={has} small={small}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

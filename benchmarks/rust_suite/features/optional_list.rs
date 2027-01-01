//! Averages a list of measurements in which some are missing.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 11;
    let mut values: Vec<Option<f64>> = Vec::new();
    for _ in 0..n {
        seed = step(seed);
        values.push(if seed % 6 == 0 {
            None
        } else {
            Some((seed % 500) as f64 / 10.0)
        });
    }
    let mut total = 0.0;
    let mut count = 0;
    let mut gaps = 0;
    let mut run = 0;
    for _ in 0..4 {
        for value in &values {
            match value {
                None => {
                    run += 1;
                    gaps = gaps.max(run);
                }
                Some(value) => {
                    run = 0;
                    total += value;
                    count += 1;
                }
            }
        }
    }
    println!(
        "optional_list n={n} mean={:.6} gaps={gaps}",
        total / count as f64
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

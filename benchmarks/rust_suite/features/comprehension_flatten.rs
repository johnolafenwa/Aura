//! Flattens rows of small floats and scales them.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let rows: Vec<Vec<f32>> = (0..n)
        .map(|i| (0..40).map(|k| ((i + k) % 16) as f32 / 4.0).collect())
        .collect();
    let flat: Vec<f32> = rows
        .iter()
        .flatten()
        .filter(|&&value| value > 0.5)
        .map(|value| value * 0.5)
        .collect();
    let mut total = 0.0;
    for &value in &flat {
        total += value as f64;
    }
    println!(
        "comprehension_flatten n={n} kept={} total={total:.3}",
        flat.len()
    );
}

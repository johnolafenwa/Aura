//! Passes Arrays through functions that make new ones.
fn normalized(values: &[f64]) -> Vec<f64> {
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let top = values.iter().copied().fold(f64::MIN, f64::max);
    let low = values.iter().copied().fold(f64::MAX, f64::min);
    let moved: Vec<f64> = values.iter().map(|value| value - mean).collect();
    moved.iter().map(|value| value / (top - low)).collect()
}

fn clip(value: f64) -> f64 {
    value.max(-0.25).min(0.25)
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let size = 1024;
    let mut values: Vec<f64> = (0..size as i64).map(|i| (i * 37 % 101) as f64).collect();
    let mut check = 0.0;
    for i in 0..n as usize {
        let ready: Vec<f64> = normalized(&values)
            .iter()
            .map(|&value| clip(value))
            .collect();
        check += ready.iter().map(|value| value * value).sum::<f64>();
        values[i % size] = (i % 50) as f64;
    }
    println!("array_from_function n={n} check={check:.5}");
}

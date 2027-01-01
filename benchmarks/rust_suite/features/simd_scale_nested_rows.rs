//! Scales and limits rows of a nested list with vector lanes.
fn limit(row: &mut [f64], gain: f64) {
    for lanes in row.chunks_exact_mut(4) {
        for value in lanes {
            *value = (*value * gain + 0.125).max(-2.0).min(2.0);
        }
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut rows: Vec<Vec<f64>> = (0..32)
        .map(|i| (0..256).map(|k| ((i * k) % 9) as f64 / 4.0).collect())
        .collect();
    for round in 0..n {
        let gain = 0.75 + (round % 3) as f64 / 4.0;
        for row in &mut rows {
            limit(row, gain);
        }
    }
    let sums: Vec<f64> = rows.iter().map(|row| row.iter().sum()).collect();
    println!(
        "simd_scale_nested_rows n={n} total={:.6}",
        sums.iter().sum::<f64>()
    );
}

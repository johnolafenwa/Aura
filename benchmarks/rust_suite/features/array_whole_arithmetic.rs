//! Adds, scales and compares whole Arrays.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let size = 4096;
    let left: Vec<f64> = (0..size).map(|i| (i % 17) as f64).collect();
    let right: Vec<f64> = (0..size).map(|i| (i % 13) as f64).collect();
    let mut total = 0.0;
    let mut above = 0;
    for i in 0..n {
        let half: Vec<f64> = left.iter().map(|value| value * 0.5).collect();
        let scaled: Vec<f64> = right.iter().map(|value| value * (i % 4) as f64).collect();
        let mixed: Vec<f64> = half.iter().zip(&scaled).map(|(a, b)| a + b).collect();
        total += mixed.iter().sum::<f64>();
        above += mixed
            .iter()
            .map(|&value| value > 20.0)
            .collect::<Vec<bool>>()
            .iter()
            .filter(|&&yes| yes)
            .count();
    }
    println!("array_whole_arithmetic n={n} total={total:.1} above={above}");
}

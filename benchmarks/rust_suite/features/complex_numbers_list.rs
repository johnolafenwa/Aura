//! Transforms a signal with complex numbers kept in a list.
use num_complex::Complex;

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let size = 64;
    let turns: Vec<Complex<f64>> = (0..size)
        .map(|k| -6.283185307179586 * k as f64 / 64.0)
        .map(|angle| Complex::new(angle.cos(), angle.sin()))
        .collect();
    let mut power = 0.0;
    for round in 0..n {
        let signal: Vec<Complex<f64>> = (0..size as i64)
            .map(|i| Complex::new(((i * 7 + round) % 13) as f64, 0.0))
            .collect();
        for k in (0..size).step_by(8) {
            let mut total = Complex::new(0.0, 0.0);
            for i in 0..size {
                total = total + signal[i] * turns[i * k % size];
            }
            power += total.re * total.re + total.im * total.im;
        }
    }
    println!("complex_numbers_list n={n} power={power:.3}");
}

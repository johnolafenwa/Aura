//! Finds the tones in a noisy signal: a fast Fourier transform there, a filter, and back.
use num_complex::Complex64;
use std::f64::consts::TAU;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn make_signal(size: usize, rng: &mut Rng) -> Vec<Complex64> {
    (0..size)
        .map(|i| {
            let t = i as f64 / size as f64;
            let tone = (TAU * 50.0 * t).sin() + 0.5 * (TAU * 120.0 * t).sin();
            let noise = rng.next() as f64 / 2147483647.0 - 0.5;
            Complex64::new(tone + noise, 0.0)
        })
        .collect()
}

/// In place, for a power of two. `sign` is -1.0 to transform and 1.0 to go back.
fn transform(values: &mut [Complex64], sign: f64) {
    let n = values.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            values.swap(i, j);
        }
    }
    let turns: Vec<Complex64> = (0..n / 2)
        .map(|k| Complex64::from_polar(1.0, sign * TAU * k as f64 / n as f64))
        .collect();
    let mut width = 2;
    while width <= n {
        let half = width / 2;
        let step = n / width;
        for start in (0..n).step_by(width) {
            for k in 0..half {
                let low = values[start + k];
                let high = values[start + k + half] * turns[k * step];
                values[start + k] = low + high;
                values[start + k + half] = low - high;
            }
        }
        width *= 2;
    }
}

fn main() {
    let bits: u32 = std::env::args().nth(1).unwrap().parse().unwrap();
    let rounds: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let size = 1usize << bits;
    let mut rng = Rng { state: 103 };
    let mut peak = 0;
    let mut power = 0.0;
    let mut kept = 0;
    let mut energy = 0.0;
    for _ in 0..rounds {
        let mut values = make_signal(size, &mut rng);
        transform(&mut values, -1.0);
        for k in 1..size / 2 {
            power += values[k].norm();
            if values[k].norm() > values[peak].norm() {
                peak = k;
            }
        }
        let limit = values[peak].norm() / 4.0;
        for value in &mut values {
            if value.norm() < limit {
                *value = Complex64::new(0.0, 0.0);
            } else {
                kept += 1;
            }
        }
        transform(&mut values, 1.0);
        for value in &values {
            energy += value.re * value.re / size as f64;
        }
    }
    println!(
        "fft_spectrum size={size} peak={peak} kept={kept} power={:.6} energy={:.4}",
        power / size as f64,
        energy / size as f64
    );
}

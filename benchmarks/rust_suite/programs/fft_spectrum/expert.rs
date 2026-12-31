//! Finds the tones in a noisy signal with rustfft, squared sizes, and one buffer.
use rustfft::{num_complex::Complex64, FftPlanner};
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

fn main() {
    let bits: u32 = std::env::args().nth(1).unwrap().parse().unwrap();
    let rounds: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let size = 1usize << bits;
    let mut rng = Rng { state: 103 };
    let mut planner = FftPlanner::new();
    let there = planner.plan_fft_forward(size);
    let back = planner.plan_fft_inverse(size);
    let zero = Complex64::new(0.0, 0.0);
    let mut scratch = vec![
        zero;
        there
            .get_inplace_scratch_len()
            .max(back.get_inplace_scratch_len())
    ];
    let tones: Vec<f64> = (0..size)
        .map(|i| {
            let t = i as f64 / size as f64;
            (TAU * 50.0 * t).sin() + 0.5 * (TAU * 120.0 * t).sin()
        })
        .collect();
    let mut values = vec![zero; size];
    let mut peak = 0;
    let mut power = 0.0;
    let mut kept = 0;
    let mut energy = 0.0;
    for _ in 0..rounds {
        for (value, tone) in values.iter_mut().zip(&tones) {
            *value = Complex64::new(tone + (rng.next() as f64 / 2147483647.0 - 0.5), 0.0);
        }
        there.process_with_scratch(&mut values, &mut scratch);
        let mut most = values[peak].norm_sqr();
        for (k, value) in values.iter().enumerate().take(size / 2).skip(1) {
            let square = value.norm_sqr();
            power += square.sqrt();
            if square > most {
                most = square;
                peak = k;
            }
        }
        let limit = most / 16.0;
        for value in &mut values {
            if value.norm_sqr() < limit {
                *value = zero;
            } else {
                kept += 1;
            }
        }
        back.process_with_scratch(&mut values, &mut scratch);
        energy += values.iter().map(|value| value.re * value.re).sum::<f64>() / size as f64;
    }
    println!(
        "fft_spectrum size={size} peak={peak} kept={kept} power={:.6} energy={:.4}",
        power / size as f64,
        energy / size as f64
    );
}

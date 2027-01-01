//! The largest singular value of an infinite matrix, cut to n by n (Benchmarks
//! Game). Each matrix product runs its rows with rayon.
use rayon::prelude::*;

fn cell(i: usize, j: usize) -> f64 {
    ((i + j) * (i + j + 1) / 2 + i + 1) as f64
}

fn product(v: &[f64], flip: bool) -> Vec<f64> {
    (0..v.len())
        .into_par_iter()
        .map(|i| {
            let terms = v.iter().enumerate();
            if flip {
                terms.map(|(j, x)| x / cell(j, i)).sum::<f64>()
            } else {
                terms.map(|(j, x)| x / cell(i, j)).sum::<f64>()
            }
        })
        .collect()
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn main() {
    let n: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut u = vec![1.0; n];
    let mut v = vec![0.0; n];
    for _ in 0..10 {
        v = product(&product(&u, false), true);
        u = product(&product(&v, false), true);
    }
    let norm = (dot(&u, &v) / dot(&v, &v)).sqrt();
    println!("spectral_norm n={n} norm={norm:.9}");
}

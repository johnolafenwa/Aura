//! Runs numbers through a stack of wide feed-forward layers, which is mostly dense
//! float32 matrix products.
//!
//! The gemm crate multiplies on every CPU, into buffers that are used again.
use gemm::{gemm, Parallelism};
use std::time::Instant;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn random_matrix(size: usize, scale: f64, rng: &mut Rng) -> Vec<f32> {
    (0..size)
        .map(|_| ((rng.next() as f64 / 2147483647.0 - 0.5) * scale) as f32)
        .collect()
}

struct Layer {
    widen: Vec<f32>,
    narrow: Vec<f32>,
    bias: Vec<f32>,
}

/// A block of numbers, and the steps to the next column and the next row.
type Block<'a> = (&'a [f32], usize, usize);

/// out = keep * out + factor * left * right, with rows of `out` next to each other.
fn multiply(
    out: &mut [f32],
    keep: bool,
    factor: f32,
    (left, left_column, left_row): Block,
    (right, right_column, right_row): Block,
    [rows, inner, columns]: [usize; 3],
) {
    assert!(out.len() == rows * columns);
    assert!(left.len() == rows * inner && right.len() == inner * columns);
    // SAFETY: the lengths match the shapes, and every step stays inside its block.
    unsafe {
        gemm(
            rows,
            columns,
            inner,
            out.as_mut_ptr(),
            1,
            columns as isize,
            keep,
            left.as_ptr(),
            left_column as isize,
            left_row as isize,
            right.as_ptr(),
            right_column as isize,
            right_row as isize,
            1.0,
            factor,
            false,
            false,
            false,
            Parallelism::Rayon(0),
        );
    }
}

fn main() {
    let width: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let depth: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let wide = 4 * width;
    let mut rng = Rng { state: 307 };
    let scale = 2.0 / (width as f64).sqrt();
    let layers: Vec<Layer> = (0..depth)
        .map(|_| Layer {
            widen: random_matrix(width * wide, scale, &mut rng),
            narrow: random_matrix(wide * width, scale, &mut rng),
            bias: random_matrix(wide, 0.1, &mut rng),
        })
        .collect();
    let mut x = random_matrix(width * width, 2.0, &mut rng);
    let started = Instant::now();
    let mut hidden = vec![0.0; width * wide];
    for layer in &layers {
        multiply(
            &mut hidden,
            false,
            1.0,
            (&x, 1, width),
            (&layer.widen, 1, wide),
            [width, width, wide],
        );
        for row in hidden.chunks_exact_mut(wide) {
            for (value, bias) in row.iter_mut().zip(&layer.bias) {
                *value = (*value + bias).max(0.0);
            }
        }
        multiply(
            &mut x,
            true,
            1.0,
            (&hidden, 1, wide),
            (&layer.narrow, 1, width),
            [width, wide, width],
        );
    }
    let mut alike = vec![0.0; width * width];
    multiply(
        &mut alike,
        false,
        1.0 / width as f32,
        (&x, 1, width),
        (&x, width, 1),
        [width, width, width],
    );
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let trace: f64 = alike
        .iter()
        .step_by(width + 1)
        .map(|&value| value as f64)
        .sum();
    let total: f64 = alike.iter().map(|value| value.abs() as f64).sum();
    let peak = x.iter().fold(0.0f32, |peak, value| peak.max(value.abs()));
    println!(
        "matmul_f32 width={width} depth={depth} energy={:.4} alike={:.4} peak={peak:.3}",
        trace / width as f64,
        total / alike.len() as f64
    );
}

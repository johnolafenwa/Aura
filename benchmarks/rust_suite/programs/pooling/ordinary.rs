//! Shrinks feature maps the way image models do, with max and average pooling of several
//! window sizes, strides and paddings, written out as plain loops.
use ndarray::{Array4, Axis};
use std::time::Instant;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }

    /// A number from 0 to 1.
    fn unit(&mut self) -> f64 {
        self.next() as f64 / 2147483647.0
    }
}

/// Numbers between -1 and 1.
fn random_array(shape: [usize; 4], rng: &mut Rng) -> Array4<f32> {
    Array4::from_shape_simple_fn(shape, || ((rng.unit() - 0.5) * 2.0) as f32)
}

enum Kind {
    Largest,
    Average,
}

struct Pool {
    kind: Kind,
    size: usize,
    stride: usize,
    padding: usize,
}

impl Pool {
    /// Windows that reach over an edge use only the numbers inside.
    fn forward(&self, x: &Array4<f32>) -> Array4<f32> {
        let (count, channels, rows, columns) = x.dim();
        let height = (rows + 2 * self.padding - self.size) / self.stride + 1;
        let width = (columns + 2 * self.padding - self.size) / self.stride + 1;
        let mut result = Array4::zeros((count, channels, height, width));
        for picture in 0..count {
            for channel in 0..channels {
                for row in 0..height {
                    let top = (row * self.stride).saturating_sub(self.padding);
                    let bottom = (row * self.stride + self.size - self.padding).min(rows);
                    for column in 0..width {
                        let left = (column * self.stride).saturating_sub(self.padding);
                        let right = (column * self.stride + self.size - self.padding).min(columns);
                        result[[picture, channel, row, column]] = match self.kind {
                            Kind::Largest => {
                                let mut largest = f32::NEG_INFINITY;
                                for i in top..bottom {
                                    for j in left..right {
                                        largest = largest.max(x[[picture, channel, i, j]]);
                                    }
                                }
                                largest
                            }
                            Kind::Average => {
                                let mut total = 0.0;
                                for i in top..bottom {
                                    for j in left..right {
                                        total += x[[picture, channel, i, j]];
                                    }
                                }
                                total / ((bottom - top) * (right - left)) as f32
                            }
                        };
                    }
                }
            }
        }
        result
    }
}

fn mean(x: &Array4<f32>) -> f64 {
    x.iter().map(|&value| value as f64).sum::<f64>() / x.len() as f64
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (count, channels, size) = (args[0], args[1], args[2]);
    let mut rng = Rng { state: 8317 };
    let pool = |kind, size, stride, padding| Pool {
        kind,
        size,
        stride,
        padding,
    };
    let pools = [
        pool(Kind::Largest, 3, 2, 1),
        pool(Kind::Average, 3, 1, 1),
        pool(Kind::Largest, 2, 2, 0),
        pool(Kind::Average, 5, 1, 2),
    ];
    let mut x = random_array([count, channels, size, size], &mut rng);
    let started = Instant::now();
    let mut means = Vec::new();
    for pool in &pools {
        x = pool.forward(&x);
        means.push(format!("{:.4}", mean(&x)));
    }
    // One number for each channel, from the whole map.
    let whole = x.mean_axis(Axis(3)).unwrap().mean_axis(Axis(2)).unwrap();
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    println!(
        "pooling pictures={count} channels={channels} side={} means={} least={:.4} most={:.4}",
        x.dim().2,
        means.join(","),
        whole.iter().fold(f32::INFINITY, |a, &b| a.min(b)),
        whole.iter().fold(f32::NEG_INFINITY, |a, &b| a.max(b))
    );
}

//! Shrinks feature maps the way image models do, with max and average pooling of several
//! window sizes, strides and paddings.
//!
//! Each window is taken apart: first whole rows are put together, then the columns of
//! that one row. A channel goes through every step before the next one, so it stays in
//! the cache.
use multiversion::multiversion;
use std::time::Instant;

const LANES: usize = 16;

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

/// `count` numbers between -scale / 2 and scale / 2.
fn numbers(count: usize, scale: f64, rng: &mut Rng) -> Vec<f32> {
    (0..count)
        .map(|_| ((rng.unit() - 0.5) * scale) as f32)
        .collect()
}

#[derive(Clone, Copy)]
struct Pool {
    largest: bool,
    size: usize,
    stride: usize,
    padding: usize,
}

impl Pool {
    #[inline(always)]
    fn join(self, a: f32, b: f32) -> f32 {
        if !self.largest {
            a + b
        } else if a > b {
            a
        } else {
            b
        }
    }

    /// The first and last places of a window that are inside.
    fn range(self, at: usize, side: usize) -> (usize, usize) {
        let first = (at * self.stride).saturating_sub(self.padding);
        (
            first,
            (at * self.stride + self.size - self.padding).min(side),
        )
    }

    /// Runs one square channel and returns the new side.
    #[inline(always)]
    fn forward(self, x: &[f32], side: usize, line: &mut [f32], out: &mut [f32]) -> usize {
        let new_side = (side + 2 * self.padding - self.size) / self.stride + 1;
        // Rows outside of the picture count as this.
        let empty = if self.largest { f32::NEG_INFINITY } else { 0.0 };
        let line = &mut line[..side + 2 * self.padding];
        line.fill(empty);
        for (row, out) in out[..new_side * new_side]
            .chunks_exact_mut(new_side)
            .enumerate()
        {
            let (top, bottom) = self.range(row, side);
            let sums = &mut line[self.padding..self.padding + side];
            sums.copy_from_slice(&x[top * side..(top + 1) * side]);
            for source in x[(top + 1) * side..bottom * side].chunks_exact(side) {
                for (sum, value) in sums.iter_mut().zip(source) {
                    *sum = self.join(*sum, *value);
                }
            }
            match (self.size, self.stride) {
                (2, 2) => self.slide::<2, 2>(line, out),
                (3, 1) => self.slide::<3, 1>(line, out),
                (3, 2) => self.slide::<3, 2>(line, out),
                (5, 1) => self.slide::<5, 1>(line, out),
                _ => unreachable!(),
            }
            if !self.largest {
                let inside = ((bottom - top) * self.size) as f32;
                let factor = 1.0 / inside;
                for value in out.iter_mut() {
                    *value *= factor;
                }
                for at in (0..self.padding).chain(new_side - self.padding..new_side) {
                    let (left, right) = self.range(at, side);
                    out[at] *= inside / ((bottom - top) * (right - left)) as f32;
                }
            }
        }
        new_side
    }

    /// Puts every `SIZE` numbers of the line together, `STRIDE` apart.
    #[inline(always)]
    fn slide<const SIZE: usize, const STRIDE: usize>(self, line: &[f32], out: &mut [f32]) {
        for (at, value) in out.iter_mut().enumerate() {
            let window: &[f32; SIZE] = line[at * STRIDE..].first_chunk().unwrap();
            let mut total = window[0];
            for &next in &window[1..] {
                total = self.join(total, next);
            }
            *value = total;
        }
    }
}

const POOLS: [Pool; 4] = {
    const fn pool(largest: bool, size: usize, stride: usize, padding: usize) -> Pool {
        Pool {
            largest,
            size,
            stride,
            padding,
        }
    }
    [
        pool(true, 3, 2, 1),
        pool(false, 3, 1, 1),
        pool(true, 2, 2, 0),
        pool(false, 5, 1, 2),
    ]
};

#[inline(always)]
fn sum(values: &[f32]) -> f64 {
    let mut lanes = [0.0f32; LANES];
    let (chunks, rest) = values.as_chunks::<LANES>();
    for chunk in chunks {
        for lane in 0..LANES {
            lanes[lane] += chunk[lane];
        }
    }
    (lanes.iter().sum::<f32>() + rest.iter().sum::<f32>()) as f64
}

struct Result {
    side: usize,
    sums: [f64; 4],
    least: f64,
    most: f64,
}

#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn run(channels: &[f32], size: usize) -> Result {
    let mut line = vec![0.0; size + 4];
    let mut buffers = [(); 2].map(|_| vec![0.0; size * size]);
    let mut result = Result {
        side: 0,
        sums: [0.0; 4],
        least: f64::INFINITY,
        most: f64::NEG_INFINITY,
    };
    for channel in channels.chunks_exact(size * size) {
        let [x, next] = &mut buffers;
        let mut side = POOLS[0].forward(channel, size, &mut line, x);
        result.sums[0] += sum(&x[..side * side]);
        for (pool, total) in POOLS[1..].iter().zip(&mut result.sums[1..]) {
            side = pool.forward(x, side, &mut line, next);
            std::mem::swap(x, next);
            *total += sum(&x[..side * side]);
        }
        let mean = sum(&x[..side * side]) / (side * side) as f64;
        result.least = result.least.min(mean);
        result.most = result.most.max(mean);
        result.side = side;
    }
    result
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (count, channels, size) = (args[0], args[1], args[2]);
    let mut rng = Rng { state: 8317 };
    let x = numbers(count * channels * size * size, 2.0, &mut rng);
    let started = Instant::now();
    let result = run(&x, size);
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let sides = [size.div_ceil(2), size.div_ceil(2), result.side, result.side];
    let means: Vec<String> = result
        .sums
        .iter()
        .zip(sides)
        .map(|(sum, side)| format!("{:.4}", sum / (count * channels * side * side) as f64))
        .collect();
    println!(
        "pooling pictures={count} channels={channels} side={} means={} least={:.4} most={:.4}",
        result.side,
        means.join(","),
        result.least,
        result.most
    );
}

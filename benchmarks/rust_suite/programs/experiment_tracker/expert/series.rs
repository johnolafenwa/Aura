//! Smooths the values of a series and thins it out.

use crate::ast::Smooth;
use crate::number::{real, sum_real};
use crate::simd;
use crate::statistics::median;
use std::collections::VecDeque;

/// The values as reals, smoothed.
pub fn smooth(units: &[i64], how: Smooth) -> Vec<f64> {
    match how {
        Smooth::None => {
            let mut reals = Vec::with_capacity(units.len());
            simd::to_reals(units, &mut reals);
            reals
        }
        Smooth::Ema(weight) => exponential(units, weight),
        Smooth::Mean(size) => moving_mean(units, size),
        Smooth::Median(size) => moving_median(units, size),
    }
}

fn exponential(units: &[i64], weight: f64) -> Vec<f64> {
    let (mut average, mut left) = (0.0, 1.0);
    let step = |v: &i64| {
        average = average * weight + (1.0 - weight) * real(*v);
        left *= weight;
        average / (1.0 - left)
    };
    units.iter().map(step).collect()
}

fn moving_mean(units: &[i64], size: usize) -> Vec<f64> {
    let mut sum = 0i128;
    let mut out = Vec::with_capacity(units.len());
    for (i, value) in units.iter().enumerate() {
        sum += i128::from(*value);
        if i >= size {
            sum -= i128::from(units[i - size]);
        }
        out.push(sum_real(sum) / (i + 1).min(size) as f64);
    }
    out
}

fn moving_median(units: &[i64], size: usize) -> Vec<f64> {
    let mut window = VecDeque::with_capacity(size);
    let mut sorted: Vec<i64> = Vec::with_capacity(size);
    let mut out = Vec::with_capacity(units.len());
    for value in units {
        if window.len() == size {
            if let Some(oldest) = window.pop_front() {
                sorted.remove(sorted.partition_point(|v| *v < oldest));
            }
        }
        window.push_back(*value);
        sorted.insert(sorted.partition_point(|v| v < value), *value);
        out.push(median(&sorted, |v| real(*v)));
    }
    out
}

/// The positions of at most `limit` points to keep, by largest triangle, three buckets.
pub fn thin(xs: &[f64], ys: &[f64], limit: usize) -> Vec<usize> {
    let n = xs.len();
    if n <= limit {
        return (0..n).collect();
    }
    let width = (n - 2) as f64 / (limit - 2) as f64;
    let edge = |i: usize| ((i as f64 * width).floor() as usize + 1).min(n - 1);
    let mut kept = Vec::with_capacity(limit);
    kept.push(0);
    let mut last = 0;
    for i in 0..limit - 2 {
        let (start, next) = (edge(i), edge(i + 1));
        let end = edge(i + 2).max(next + 1);
        let count = (end - next) as f64;
        let cx = xs[next..end].iter().fold(0.0, |sum, x| sum + x) / count;
        let cy = ys[next..end].iter().fold(0.0, |sum, y| sum + y) / count;
        let (px, py) = (xs[last], ys[last]);
        let (mut largest, mut chosen) = (-1.0, start);
        for k in start..next {
            let size = ((px - cx) * (ys[k] - py) - (px - xs[k]) * (cy - py)).abs();
            if size > largest {
                largest = size;
                chosen = k;
            }
        }
        kept.push(chosen);
        last = chosen;
    }
    kept.push(n - 1);
    kept
}

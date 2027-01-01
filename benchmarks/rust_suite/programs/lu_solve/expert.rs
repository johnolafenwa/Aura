//! Solves dense linear systems with a blocked elimination: narrow panels, and one fast
//! matrix product from the matrixmultiply crate for the rest of each step.
const RIGHT_SIDES: usize = 4;
const PANEL: usize = 32;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn axpy(target: &mut [f64], scale: f64, source: &[f64]) {
    for (t, s) in target.iter_mut().zip(source) {
        *t -= scale * s;
    }
}

fn two_rows(a: &mut [f64], n: usize, upper: usize, lower: usize) -> (&[f64], &mut [f64]) {
    let (head, tail) = a.split_at_mut(lower * n);
    (&head[upper * n..(upper + 1) * n], &mut tail[..n])
}

fn factor(a: &mut [f64], n: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..n).collect();
    for start in (0..n).step_by(PANEL) {
        let end = (start + PANEL).min(n);
        for k in start..end {
            let mut best = k;
            for i in k + 1..n {
                if a[i * n + k].abs() > a[best * n + k].abs() {
                    best = i;
                }
            }
            if best != k {
                let (head, tail) = a.split_at_mut(best * n);
                head[k * n..(k + 1) * n].swap_with_slice(&mut tail[..n]);
                order.swap(k, best);
            }
            let pivot = a[k * n + k];
            for i in k + 1..n {
                let (upper, lower) = two_rows(a, n, k, i);
                let scale = lower[k] / pivot;
                lower[k] = scale;
                axpy(&mut lower[k + 1..end], scale, &upper[k + 1..end]);
            }
        }
        if end == n {
            break;
        }
        for i in start + 1..end {
            for k in start..i {
                let (upper, lower) = two_rows(a, n, k, i);
                let scale = lower[k];
                axpy(&mut lower[end..], scale, &upper[end..]);
            }
        }
        let rest = n - end;
        let base = a.as_mut_ptr();
        // SAFETY: the three blocks lie inside the n by n matrix and do not overlap.
        unsafe {
            matrixmultiply::dgemm(
                rest,
                end - start,
                rest,
                -1.0,
                base.add(end * n + start),
                n as isize,
                1,
                base.add(start * n + end),
                n as isize,
                1,
                1.0,
                base.add(end * n + end),
                n as isize,
                1,
            );
        }
    }
    order
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    let mut lanes = [0.0; 8];
    let (a_chunks, b_chunks) = (a.chunks_exact(8), b.chunks_exact(8));
    let rest: f64 = a_chunks
        .remainder()
        .iter()
        .zip(b_chunks.remainder())
        .map(|(x, y)| x * y)
        .sum();
    for (x, y) in a_chunks.zip(b_chunks) {
        for lane in 0..8 {
            lanes[lane] += x[lane] * y[lane];
        }
    }
    lanes.iter().sum::<f64>() + rest
}

fn solve(a: &[f64], order: &[usize], b: &[f64], x: &mut Vec<f64>) {
    let n = order.len();
    x.clear();
    x.extend(order.iter().map(|&row| b[row]));
    for (i, row) in a.chunks_exact(n).enumerate() {
        x[i] -= dot(&row[..i], &x[..i]);
    }
    for (i, row) in a.chunks_exact(n).enumerate().rev() {
        x[i] = (x[i] - dot(&row[i + 1..], &x[i + 1..])) / row[i];
    }
}

fn main() {
    let n: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 101 };
    let mut a: Vec<f64> = (0..n * n)
        .map(|_| rng.next() as f64 / 2147483647.0 - 0.5)
        .collect();
    for i in 0..n {
        a[i * n + i] += 4.0;
    }
    let order = factor(&mut a, n);
    let mut sum = 0.0;
    let mut largest: f64 = 0.0;
    let mut x = Vec::with_capacity(n);
    for _ in 0..RIGHT_SIDES {
        let b: Vec<f64> = (0..n).map(|_| (rng.next() % 1000) as f64 / 100.0).collect();
        solve(&a, &order, &b, &mut x);
        for value in &x {
            sum += value;
            largest = largest.max(value.abs());
        }
    }
    println!("lu_solve n={n} sum={sum:.6} largest={largest:.6}");
}

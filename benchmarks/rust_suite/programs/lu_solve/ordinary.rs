//! Solves dense linear systems by elimination with row swaps, then substitution.
const RIGHT_SIDES: usize = 4;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn random_matrix(n: usize, rng: &mut Rng) -> Vec<Vec<f64>> {
    let mut rows: Vec<Vec<f64>> = Vec::new();
    for _ in 0..n {
        rows.push(
            (0..n)
                .map(|_| rng.next() as f64 / 2147483647.0 - 0.5)
                .collect(),
        );
    }
    for (i, row) in rows.iter_mut().enumerate() {
        row[i] += 4.0;
    }
    rows
}

/// Turns `a` into its two triangles in place, and returns the order of its rows.
fn factor(a: &mut [Vec<f64>]) -> Vec<usize> {
    let n = a.len();
    let mut order: Vec<usize> = (0..n).collect();
    for k in 0..n {
        let mut best = k;
        for i in k + 1..n {
            if a[i][k].abs() > a[best][k].abs() {
                best = i;
            }
        }
        if best != k {
            a.swap(k, best);
            order.swap(k, best);
        }
        let pivot = a[k][k];
        for i in k + 1..n {
            let scale = a[i][k] / pivot;
            a[i][k] = scale;
            for j in k + 1..n {
                a[i][j] -= scale * a[k][j];
            }
        }
    }
    order
}

fn solve(a: &[Vec<f64>], order: &[usize], b: &[f64]) -> Vec<f64> {
    let n = a.len();
    let mut x: Vec<f64> = order.iter().map(|&row| b[row]).collect();
    for i in 0..n {
        let mut total = x[i];
        for j in 0..i {
            total -= a[i][j] * x[j];
        }
        x[i] = total;
    }
    for i in (0..n).rev() {
        let mut total = x[i];
        for j in i + 1..n {
            total -= a[i][j] * x[j];
        }
        x[i] = total / a[i][i];
    }
    x
}

fn main() {
    let n: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 101 };
    let mut a = random_matrix(n, &mut rng);
    let order = factor(&mut a);
    let mut sum = 0.0;
    let mut largest: f64 = 0.0;
    for _ in 0..RIGHT_SIDES {
        let b: Vec<f64> = (0..n).map(|_| (rng.next() % 1000) as f64 / 100.0).collect();
        for value in solve(&a, &order, &b) {
            sum += value;
            largest = largest.max(value.abs());
        }
    }
    println!("lu_solve n={n} sum={sum:.6} largest={largest:.6}");
}

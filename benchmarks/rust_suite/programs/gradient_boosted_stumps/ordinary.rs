// Trains gradient boosted one-split trees on 8 features.
use std::collections::HashSet;

const FEATURES: usize = 8;
const ROUNDS: usize = 20;
const RATE: f64 = 0.3;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

impl Rng {
    fn unit(&mut self) -> f64 {
        (self.next() % 1000000) as f64 / 1000000.0
    }
}

struct Stump {
    feature: usize,
    threshold: f64,
    left: f64,
    right: f64,
}

impl Stump {
    fn predict(&self, value: f64) -> f64 {
        if value <= self.threshold {
            self.left
        } else {
            self.right
        }
    }
}

struct Data {
    columns: Vec<Vec<f64>>,
    target: Vec<f64>,
}

fn make_data(rng: &mut Rng, rows: usize) -> Data {
    let mut columns: Vec<Vec<f64>> = vec![Vec::new(); FEATURES];
    let mut target = Vec::new();
    for i in 0..rows {
        for column in &mut columns {
            column.push(rng.unit());
        }
        let mut y = 3.0 * columns[0][i] + 2.0 * columns[1][i] * columns[2][i];
        if columns[3][i] > 0.6 {
            y += 1.5;
        }
        target.push(y + 0.2 * rng.unit());
    }
    Data { columns, target }
}

fn best_split(data: &Data, orders: &[Vec<usize>], residuals: &[f64]) -> Stump {
    let rows = residuals.len();
    let total: f64 = residuals.iter().sum();
    let mut best = Stump {
        feature: 0,
        threshold: 0.0,
        left: 0.0,
        right: 0.0,
    };
    let mut best_gain = -1.0;
    for f in 0..FEATURES {
        let column = &data.columns[f];
        let order = &orders[f];
        let mut left = 0.0;
        for i in 0..rows - 1 {
            let row = order[i];
            left += residuals[row];
            let value = column[row];
            let following = column[order[i + 1]];
            if value == following {
                continue;
            }
            let left_count = (i + 1) as f64;
            let right_count = (rows - i - 1) as f64;
            let right = total - left;
            let gain = left * left / left_count + right * right / right_count;
            if gain > best_gain {
                best_gain = gain;
                best = Stump {
                    feature: f,
                    threshold: (value + following) / 2.0,
                    left: left / left_count,
                    right: right / right_count,
                };
            }
        }
    }
    best
}

fn mean_square(residuals: &[f64]) -> f64 {
    residuals.iter().map(|r| r * r).sum::<f64>() / residuals.len() as f64
}

fn main() {
    let rows: usize = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(0);
    let mut rng = Rng { state: 37 };
    let data = make_data(&mut rng, rows);
    let mut orders = Vec::new();
    for column in &data.columns {
        let mut order: Vec<usize> = (0..rows).collect();
        order.sort_by(|&a, &b| column[a].total_cmp(&column[b]));
        orders.push(order);
    }
    let mut residuals = data.target.clone();
    let first = mean_square(&residuals);
    let mut stumps = Vec::new();
    for _ in 0..ROUNDS {
        let stump = best_split(&data, &orders, &residuals);
        let column = &data.columns[stump.feature];
        for (residual, &value) in residuals.iter_mut().zip(column) {
            *residual -= RATE * stump.predict(value);
        }
        stumps.push(stump);
    }
    let used: HashSet<usize> = stumps.iter().map(|stump| stump.feature).collect();
    println!(
        "gradient_boosted_stumps rows={rows} first={first:.6} last={:.6} used={}",
        mean_square(&residuals),
        used.len()
    );
}

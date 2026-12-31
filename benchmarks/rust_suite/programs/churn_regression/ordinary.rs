//! Learns which customers leave with logistic regression, on whole arrays at a time.
use ndarray::{Array1, Array2, Axis};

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
        self.next() as f64 / 2147483647.0
    }
}

fn main() {
    let rows: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let features = 16;
    let rounds: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 113 };
    let truth: Vec<f64> = (0..features).map(|_| rng.unit() * 2.0 - 1.0).collect();
    let mut inputs = Vec::new();
    let mut labels = Vec::new();
    for _ in 0..rows {
        let mut score = rng.unit() - 0.5;
        for weight in &truth {
            let value = rng.unit() * 2.0 + 3.0;
            inputs.push(value);
            score += weight * (value - 4.0);
        }
        labels.push(if score > 0.0 { 1.0 } else { 0.0 });
    }
    let raw = Array2::from_shape_vec((rows, features), inputs).unwrap();
    let y = Array1::from(labels);

    // Give each feature a mean of zero and a spread of one.
    let centered = &raw - &raw.mean_axis(Axis(0)).unwrap();
    let spread = (&centered * &centered).mean_axis(Axis(0)).unwrap().sqrt();
    let x = &centered / &spread;
    let turned = x.t();
    let mut weights: Array1<f64> = Array1::zeros(features);
    let mut loss = 0.0;
    for _ in 0..rounds {
        let guess = 1.0 / ((x.dot(&weights) * -1.0).exp() + 1.0);
        let error = guess - &y;
        loss = (&error * &error).mean().unwrap();
        weights = weights - turned.dot(&error) * (0.5 / rows as f64);
    }
    let guess = 1.0 / ((x.dot(&weights) * -1.0).exp() + 1.0);
    let right = (&guess - &y)
        .iter()
        .filter(|error| error.abs() < 0.5)
        .count();
    println!(
        "churn_regression rows={rows} rounds={rounds} loss={loss:.9} right={right} norm={:.9}",
        weights.dot(&weights)
    );
}

//! Computes softmax-like weights from a field with comprehensions.
struct Head {
    scores: Vec<f64>,
    scale: f64,
}

impl Head {
    fn weights(&self) -> Vec<f64> {
        let top = self.scores.iter().copied().fold(f64::MIN, f64::max);
        let raised: Vec<f64> = self
            .scores
            .iter()
            .map(|score| ((score - top) * self.scale).exp())
            .collect();
        let total: f64 = raised.iter().sum();
        raised.iter().map(|value| value / total).collect()
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut head = Head {
        scores: (0..64).map(|i| (i * 7 % 50) as f64 / 10.0).collect(),
        scale: 0.5,
    };
    let mut total = 0.0;
    for round in 0..n / 64 + 1 {
        head.scores[(round % 64) as usize] = (round % 9) as f64 / 3.0;
        let weights = head.weights();
        total += weights[(round % 64) as usize];
    }
    println!("comprehension_in_method n={n} total={total:.6}");
}

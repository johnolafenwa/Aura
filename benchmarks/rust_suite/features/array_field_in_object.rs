//! Updates an Array that lives inside a model object.
struct Model {
    weights: Vec<f32>,
    rate: f32,
}

impl Model {
    fn predict(&self, features: &[f32], row: usize) -> f32 {
        let mut total = 0.0;
        for k in 0..16 {
            total += self.weights[k] * features[row * 16 + k];
        }
        total
    }

    fn learn(&mut self, features: &[f32], row: usize, error: f32) {
        for k in 0..16 {
            self.weights[k] -= self.rate * error * features[row * 16 + k];
        }
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let features: Vec<f32> = (0..16 * 128)
        .map(|i| ((i * 7) % 11) as f32 / 11.0)
        .collect();
    let mut model = Model {
        weights: vec![0.0; 16],
        rate: 0.03125,
    };
    let mut loss = 0.0;
    for _ in 0..n {
        for row in 0..128 {
            let error = model.predict(&features, row) - (row % 3) as f32;
            loss += (error * error) as f64;
            model.learn(&features, row, error);
        }
    }
    println!("array_field_in_object n={n} loss={loss:.3}");
}

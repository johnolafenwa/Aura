//! Runs a small network made of layer objects, with weights in rows.
struct Layer {
    weights: Vec<Vec<f32>>,
    bias: Vec<f32>,
}

impl Layer {
    fn forward(&self, inputs: &[f32]) -> Vec<f32> {
        let mut out = Vec::new();
        for (i, row) in self.weights.iter().enumerate() {
            let mut total = self.bias[i];
            for k in 0..row.len() {
                total += row[k] * inputs[k];
            }
            out.push(total.max(0.0));
        }
        out
    }
}

fn layer(size: i64, salt: i64) -> Layer {
    let weights = (0..size)
        .map(|i| {
            (0..size)
                .map(|k| ((i * 7 + k * salt) % 19 - 9) as f32 / 64.0)
                .collect()
        })
        .collect();
    Layer {
        weights,
        bias: (0..size).map(|i| (i % 3) as f32 / 8.0).collect(),
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let layers: Vec<Layer> = (3..7).map(|salt| layer(64, salt)).collect();
    let mut check = 0.0;
    for i in 0..n {
        let mut values: Vec<f32> = (0..64).map(|k| ((i + k) % 10) as f32 / 10.0).collect();
        for layer in &layers {
            values = layer.forward(&values);
        }
        check += values.iter().sum::<f32>() as f64;
    }
    println!("float_layer_objects n={n} check={check:.2}");
}

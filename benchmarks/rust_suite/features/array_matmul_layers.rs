//! Multiplies a batch through a list of weight matrices.
struct Net {
    layers: Vec<Vec<f64>>,
}

fn matmul(left: &[f64], right: &[f64], size: usize) -> Vec<f64> {
    let mut out = vec![0.0; size * size];
    for row in 0..size {
        for k in 0..size {
            let scale = left[row * size + k];
            for column in 0..size {
                out[row * size + column] += scale * right[k * size + column];
            }
        }
    }
    out
}

impl Net {
    fn forward(&self, batch: &[f64], size: usize) -> Vec<f64> {
        let mut now = batch.to_vec();
        for weights in &self.layers {
            now = matmul(&now, weights, size)
                .iter()
                .map(|value| value.max(0.0))
                .collect();
        }
        now
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let size = 48;
    let layers = (5..8)
        .map(|salt| {
            (0..(size * size) as i64)
                .map(|i| ((i * salt) % 9 - 4) as f64 / 32.0)
                .collect()
        })
        .collect();
    let net = Net { layers };
    let mut total = 0.0;
    for i in 0..n {
        let batch = vec![(i % 4 + 1) as f64; size * size];
        total += net.forward(&batch, size).iter().sum::<f64>();
    }
    println!("array_matmul_layers n={n} total={total:.4}");
}

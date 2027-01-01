//! Grows a key and value cache per layer, as text generation does.
struct LayerCache {
    keys: Vec<f32>,
    values: Vec<f32>,
    width: usize,
}

impl LayerCache {
    fn add(&mut self, key: &[f32], value: &[f32]) {
        self.keys.extend_from_slice(key);
        self.values.extend_from_slice(value);
    }

    fn read(&self, query: &[f32]) -> f32 {
        let mut best = -1.0;
        let mut answer = 0.0;
        for row in 0..self.keys.len() / self.width {
            let mut score = 0.0;
            for k in 0..self.width {
                score += self.keys[row * self.width + k] * query[k];
            }
            if score > best {
                best = score;
                answer = self.values[row * self.width];
            }
        }
        answer
    }
}

struct Cache {
    layers: Vec<LayerCache>,
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let width = 32;
    let mut cache = Cache {
        layers: (0..4)
            .map(|_| LayerCache {
                keys: Vec::new(),
                values: Vec::new(),
                width,
            })
            .collect(),
    };
    let mut check = 0.0;
    for token in 0..n {
        for depth in 0..4 {
            let row: Vec<f32> = (0..width as i64)
                .map(|k| ((token * 7 + k * depth as i64) % 11) as f32 / 11.0)
                .collect();
            cache.layers[depth].add(&row, &row);
            check += cache.layers[depth].read(&row) as f64;
        }
    }
    println!(
        "object_cache_layers n={n} check={check:.4} kept={}",
        cache.layers[3].keys.len()
    );
}

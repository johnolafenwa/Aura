//! Multiplies vectors kept in an object, eight numbers at a time.
struct Store {
    data: Vec<f32>,
    width: usize,
}

impl Store {
    fn score(&self, row: usize, query: &[f32]) -> f32 {
        let mut total = [0.0f32; 8];
        for i in (0..self.width).step_by(8) {
            let left = &self.data[row * self.width + i..row * self.width + i + 8];
            let right = &query[i..i + 8];
            for lane in 0..8 {
                total[lane] += left[lane] * right[lane];
            }
        }
        total.iter().sum()
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let store = Store {
        data: (0..64 * 256).map(|i| ((i * 7) % 13) as f32 / 8.0).collect(),
        width: 256,
    };
    let query: Vec<f32> = (0..256).map(|i| (i % 5) as f32 / 4.0).collect();
    let mut total = 0.0;
    for i in 0..n as usize {
        total += store.score(i % 64, &query) as f64;
    }
    println!("simd_dot_from_field n={n} total={total:.3}");
}

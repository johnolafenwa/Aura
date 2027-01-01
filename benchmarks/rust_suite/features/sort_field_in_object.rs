//! Sorts numbers in a field of an object and searches them.
struct Quantiles {
    values: Vec<f64>,
    sorted: bool,
}

impl Quantiles {
    fn add(&mut self, value: f64) {
        self.values.push(value);
        self.sorted = false;
    }

    fn at(&mut self, share: f64) -> f64 {
        if !self.sorted {
            self.values.sort_by(|a, b| a.partial_cmp(b).unwrap());
            self.sorted = true;
        }
        self.values[(share * (self.values.len() - 1) as f64) as usize]
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 13;
    let mut quantiles = Quantiles {
        values: Vec::new(),
        sorted: true,
    };
    for _ in 0..n {
        seed = step(seed);
        quantiles.add((seed % 1000003) as f64 / 7.0);
    }
    let low = quantiles.at(0.1);
    let middle = quantiles.at(0.5);
    let high = quantiles.at(0.99);
    println!("sort_field_in_object n={n} low={low:.4} middle={middle:.4} high={high:.4}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

//! Keeps a moving average with a deque inside an object.
use std::collections::VecDeque;

struct Average {
    recent: VecDeque<f64>,
    total: f64,
}

impl Average {
    fn add(&mut self, value: f64) -> f64 {
        self.recent.push_back(value);
        self.total += value;
        if self.recent.len() > 50 {
            self.total -= self.recent.pop_front().unwrap();
        }
        self.total / self.recent.len() as f64
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut average = Average {
        recent: VecDeque::new(),
        total: 0.0,
    };
    let mut check = 0.0;
    for i in 0..n {
        check += average.add((i * 31 % 1009) as f64);
    }
    println!("deque_in_object n={n} check={check:.4}");
}

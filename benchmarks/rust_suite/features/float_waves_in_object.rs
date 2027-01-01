//! Keeps the state of a rotating filter in an object.
struct Filter {
    phase: f64,
    rate: f64,
    low: f64,
    high: f64,
}

impl Filter {
    fn step(&mut self, sample: f64) -> f64 {
        self.phase += self.rate;
        if self.phase > 6.283185307179586 {
            self.phase -= 6.283185307179586;
        }
        self.low = self.low * 0.9 + sample * 0.1;
        self.high = sample - self.low;
        self.high * self.phase.sin() + self.low * self.phase.cos()
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut filter = Filter {
        phase: 0.0,
        rate: 0.013,
        low: 0.0,
        high: 0.0,
    };
    let mut energy = 0.0;
    for i in 0..n {
        let out = filter.step((i % 100) as f64 / 50.0 - 1.0);
        energy += out * out;
    }
    println!(
        "float_waves_in_object n={n} energy={energy:.5} low={:.6}",
        filter.low
    );
}

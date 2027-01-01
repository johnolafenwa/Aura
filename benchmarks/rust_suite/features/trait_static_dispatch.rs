//! Calls trait methods through a generic function.
trait Meter {
    fn read(&self, at: i64) -> i64;

    fn twice(&self, at: i64) -> i64 {
        self.read(at) * 2
    }
}

struct Linear {
    slope: i64,
}

struct Wave {
    size: i64,
}

impl Meter for Linear {
    fn read(&self, at: i64) -> i64 {
        self.slope * at % 1000
    }
}

impl Meter for Wave {
    fn read(&self, at: i64) -> i64 {
        at * at % self.size
    }

    fn twice(&self, at: i64) -> i64 {
        self.read(at) + self.read(at + 1)
    }
}

fn measure<M: Meter>(meter: &M, n: i64) -> i64 {
    let mut total = 0;
    for i in 0..n {
        total += meter.read(i) + meter.twice(i);
    }
    total
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let linear = measure(&Linear { slope: 7 }, n);
    let wave = measure(&Wave { size: 97 }, n);
    println!("trait_static_dispatch n={n} linear={linear} wave={wave}");
}

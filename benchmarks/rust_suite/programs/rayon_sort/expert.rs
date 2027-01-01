//! Sorts a list of numbers on every core with the faster of rayon's two sorts,
//! which does not keep equal values in order and needs no second buffer.
use rayon::prelude::*;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn main() {
    let n: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 41 };
    let mut values: Vec<i64> = (0..n).map(|_| rng.next() * 1000003 % 1000000007).collect();
    values.par_sort_unstable();
    let checksum = values
        .iter()
        .fold(0, |sum, value| (sum * 31 + value) % 1000000007);
    println!(
        "rayon_sort n={n} least={} middle={} greatest={} checksum={checksum}",
        values[0],
        values[n / 2],
        values[n - 1]
    );
}

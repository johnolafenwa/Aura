//! Walks two lists side by side, with and without positions.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 29;
    let mut left = Vec::new();
    let mut right = Vec::new();
    for _ in 0..n {
        seed = step(seed);
        left.push(seed % 1000);
        right.push(seed / 1000 % 1000);
    }
    let mut dot = 0;
    let mut ahead = 0;
    for (a, b) in left.iter().zip(&right) {
        dot += a * b;
        if a > b {
            ahead += 1;
        }
    }
    let mut moment = 0;
    for (i, a) in left.iter().enumerate() {
        moment += i as i64 % 64 * a;
    }
    println!("tuple_zip_lists n={n} dot={dot} ahead={ahead} moment={moment}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

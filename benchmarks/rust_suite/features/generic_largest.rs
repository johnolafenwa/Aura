//! Finds the largest element of lists of different types.
fn largest<T: PartialOrd>(values: &[T]) -> usize {
    let mut best = 0;
    for i in 1..values.len() {
        if values[i] > values[best] {
            best = i;
        }
    }
    best
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 17;
    let mut whole = Vec::new();
    let mut real = Vec::new();
    let mut texts = Vec::new();
    for i in 0..n {
        seed = step(seed);
        whole.push(seed);
        real.push((seed % 9999991) as f64);
        if i % 10 == 0 {
            texts.push(seed.to_string());
        }
    }
    let mut places = 0;
    for _ in 0..4 {
        places += largest(&whole) + largest(&real) + largest(&texts);
    }
    println!("generic_largest n={n} places={places}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

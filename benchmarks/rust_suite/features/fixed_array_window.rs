//! Keeps the last eight numbers in a fixed array.
fn push(window: &mut [i64; 8], at: usize, value: i64) {
    window[at % 8] = value;
}

fn spread(window: &[i64; 8]) -> i64 {
    let mut low = window[0];
    let mut high = window[0];
    for &value in window {
        low = low.min(value);
        high = high.max(value);
    }
    high - low
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut window = [0; 8];
    let mut seed = 19;
    let mut total = 0;
    for i in 0..n as usize {
        seed = step(seed);
        push(&mut window, i, seed % 1000);
        total += spread(&window);
    }
    println!("fixed_array_window n={n} total={total}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

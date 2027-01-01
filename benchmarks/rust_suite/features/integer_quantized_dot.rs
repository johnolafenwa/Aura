//! Multiplies rows of 8-bit weights, as quantized models do.
fn dot(weights: &[i8], start: usize, inputs: &[i8]) -> i32 {
    let mut total = 0;
    for i in 0..inputs.len() {
        total += weights[start + i] as i32 * inputs[i] as i32;
    }
    total
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let size = 256;
    let mut seed = 23;
    let mut weights: Vec<i8> = Vec::new();
    for _ in 0..size * 32 {
        seed = step(seed);
        weights.push((seed % 255 - 127) as i8);
    }
    let inputs: Vec<i8> = (0..size).map(|i| (i * 7 % 200 - 100) as i8).collect();
    let mut total = 0;
    for i in 0..n as usize {
        total += dot(&weights, i % 32 * size, &inputs) as i64 * (i as i64 % 3);
    }
    println!("integer_quantized_dot n={n} total={total}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

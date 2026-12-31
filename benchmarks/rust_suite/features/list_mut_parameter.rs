//! Functions change lists of small integers passed to them.
fn brighten(pixels: &mut Vec<u8>, amount: u8) {
    for i in 0..pixels.len() {
        pixels[i] = pixels[i].saturating_add(amount);
    }
}

fn mix(samples: &mut Vec<i32>, pixels: &Vec<u8>) {
    for i in 0..samples.len() {
        samples[i] = samples[i] / 2 + pixels[i] as i32;
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 19;
    let mut pixels: Vec<u8> = Vec::new();
    let mut samples: Vec<i32> = Vec::new();
    for _ in 0..n {
        seed = step(seed);
        pixels.push((seed % 256) as u8);
        samples.push((seed % 5000) as i32);
    }
    for _ in 0..6 {
        brighten(&mut pixels, 9);
        mix(&mut samples, &pixels);
    }
    let mut total = 0;
    for i in 0..n as usize {
        total += samples[i] as i64 * (i as i64 % 3) + pixels[i] as i64;
    }
    println!("list_mut_parameter n={n} total={total}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

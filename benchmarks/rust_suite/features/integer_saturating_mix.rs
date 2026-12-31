//! Mixes sound samples that must not overflow.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 29;
    let mut left: Vec<i16> = Vec::new();
    let mut right: Vec<i16> = Vec::new();
    for _ in 0..n {
        seed = step(seed);
        left.push((seed % 65000 - 32500) as i16);
        right.push((seed / 7 % 65000 - 32500) as i16);
    }
    let mut mixed: Vec<i16> = vec![0; n as usize];
    for round in 0..4 {
        for i in 0..n as usize {
            mixed[i] = left[i].saturating_add(right[i]).saturating_sub(round);
        }
    }
    let mut clipped = 0;
    let mut total = 0;
    for &sample in &mixed {
        if sample == 32767 || sample <= -32765 {
            clipped += 1;
        }
        total += sample as i64;
    }
    println!("integer_saturating_mix n={n} clipped={clipped} total={total}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

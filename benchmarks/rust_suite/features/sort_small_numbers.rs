//! Sorts lists of small number types.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 23;
    let mut shorts: Vec<i16> = Vec::new();
    let mut reals: Vec<f32> = Vec::new();
    for _ in 0..n {
        seed = step(seed);
        shorts.push((seed % 60000 - 30000) as i16);
        reals.push((seed % 100000) as f32 / 16.0);
    }
    shorts.sort_by(|a, b| b.cmp(a));
    reals.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mut check = 0;
    for i in (0..n as usize).step_by(7) {
        check += shorts[i] as i64 * (i as i64 % 5) + (reals[i] * 16.0) as i64;
    }
    println!(
        "sort_small_numbers n={n} top={} low={:.2} check={check}",
        shorts[0], reals[0]
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

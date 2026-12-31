//! Sorts numbers by a weight looked up in a list.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 17;
    let mut weights = Vec::new();
    for _ in 0..n {
        seed = step(seed);
        weights.push(seed % 5000);
    }
    let mut order: Vec<i64> = (0..n).collect();
    order.sort_by_key(|&i| weights[i as usize] * 10 + i % 10);
    let mut check = 0;
    for (i, place) in order.iter().enumerate() {
        check = (check * 31 + place * (i as i64 % 5)) % 1000000007;
    }
    println!("closure_sort_key n={n} first={} check={check}", order[0]);
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

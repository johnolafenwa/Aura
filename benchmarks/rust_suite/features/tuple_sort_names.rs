//! Sorts (score, name) pairs by both parts.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 13;
    let mut rows: Vec<(i64, String)> = Vec::new();
    for _ in 0..n {
        seed = step(seed);
        rows.push((seed % 500, format!("player{}", seed % 10007)));
    }
    rows.sort();
    let mut check = 0;
    for (place, (score, name)) in rows.iter().enumerate() {
        check = (check * 31 + score * (place as i64 + 1) + name.len() as i64) % 1000000007;
    }
    println!("tuple_sort_names n={n} check={check}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

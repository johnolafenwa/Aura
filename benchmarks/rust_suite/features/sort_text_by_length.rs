//! Sorts words by length and then by letters.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 19;
    let mut words = Vec::new();
    for _ in 0..n {
        seed = step(seed);
        words.push(format!(
            "{:x}{}",
            seed % 100000,
            "y".repeat((seed % 4) as usize)
        ));
    }
    let mut ranked = words.clone();
    ranked.sort_by_cached_key(|word| (word.len(), word.clone()));
    let mut check = 0;
    for (i, word) in ranked.iter().enumerate() {
        check = (check * 31 + word.len() * i) % 1000000007;
    }
    println!(
        "sort_text_by_length n={n} first={} last={} check={check}",
        ranked[0],
        ranked[ranked.len() - 1]
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

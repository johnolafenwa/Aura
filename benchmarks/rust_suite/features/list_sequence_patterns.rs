//! Matches short lists by their shape.
fn worth(cards: &[i64]) -> i64 {
    match cards {
        [] => 0,
        [only] => *only,
        [first, second] => first * second,
        [first, rest @ ..] => first + rest.to_vec().iter().sum::<i64>(),
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 31;
    let mut hands: Vec<Vec<i64>> = Vec::new();
    for _ in 0..n {
        seed = step(seed);
        hands.push((0..seed % 5).map(|k| (seed / (k + 1)) % 13).collect());
    }
    let mut total = 0;
    for _ in 0..4 {
        for hand in &hands {
            total += worth(hand);
        }
    }
    println!("list_sequence_patterns n={n} total={total}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

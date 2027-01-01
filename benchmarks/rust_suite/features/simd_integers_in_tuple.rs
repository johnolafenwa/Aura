//! Finds the lowest and highest token numbers with vector lanes.
fn bounds(values: &[i64]) -> (i64, i64) {
    let mut low: [i64; 4] = values[..4].try_into().unwrap();
    let mut high = low;
    for lanes in values[4..].chunks_exact(4) {
        for k in 0..4 {
            low[k] = low[k].min(lanes[k]);
            high[k] = high[k].max(lanes[k]);
        }
    }
    (
        low.into_iter().min().unwrap(),
        high.into_iter().max().unwrap(),
    )
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 7;
    let mut values = Vec::new();
    for _ in 0..4096 {
        seed = step(seed);
        values.push(seed % 50000);
    }
    let mut check = 0;
    for i in 0..n as usize {
        let start = i % 256 * 4;
        let (low, high) = bounds(&values[start..start + 512]);
        check += high - low;
    }
    println!("simd_integers_in_tuple n={n} check={check}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

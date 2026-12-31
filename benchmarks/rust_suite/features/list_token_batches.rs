//! Cuts token lists into padded batches, as a training loop does.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let n = n as usize;
    let mut seed = 37;
    let mut examples: Vec<Vec<i32>> = Vec::new();
    for _ in 0..n {
        seed = step(seed);
        let length = 4 + seed % 28;
        examples.push(
            (0..length)
                .map(|k| ((seed / 7 + k * 31) % 32000 + 1) as i32)
                .collect(),
        );
    }
    let mut tokens = 0;
    let mut padding = 0;
    let mut check = 0;
    for start in (0..n - 7).step_by(8) {
        let mut longest = 0;
        for row in examples[start..start + 8].to_vec() {
            longest = longest.max(row.len());
        }
        let mut batch: Vec<i32> = Vec::new();
        for i in start..start + 8 {
            for &token in &examples[i] {
                batch.push(token);
            }
            for _ in 0..longest - examples[i].len() {
                batch.push(0);
            }
            tokens += examples[i].len();
        }
        padding += longest * 8;
        for k in (0..batch.len()).step_by(3) {
            check += batch[k] as i64;
        }
    }
    println!(
        "list_token_batches n={n} tokens={tokens} padding={} check={check}",
        padding - tokens
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

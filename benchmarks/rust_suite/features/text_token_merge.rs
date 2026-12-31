//! Repeatedly merges the most common token pair of a text.
use std::collections::HashMap;

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let text = "low lower lowest new newer newest wide wider widest ".repeat(n as usize / 52 + 1);
    let mut tokens: Vec<i32> = text.bytes().map(|code| code as i32).collect();
    for merge in 0..12 {
        let mut counts: HashMap<(i32, i32), i64> = HashMap::new();
        for i in 0..tokens.len() - 1 {
            *counts.entry((tokens[i], tokens[i + 1])).or_insert(0) += 1;
        }
        let mut best = (0, 0);
        let mut most = 0;
        for (&pair, &count) in &counts {
            if count > most || (count == most && pair < best) {
                best = pair;
                most = count;
            }
        }
        let mut merged = Vec::new();
        let mut i = 0;
        while i < tokens.len() {
            if i + 1 < tokens.len() && tokens[i] == best.0 && tokens[i + 1] == best.1 {
                merged.push(256 + merge);
                i += 2;
            } else {
                merged.push(tokens[i]);
                i += 1;
            }
        }
        tokens = merged;
    }
    let mut check = 0;
    for &token in &tokens {
        check = (check * 31 + token as i64) % 1000000007;
    }
    println!(
        "text_token_merge n={n} tokens={} check={check}",
        tokens.len()
    );
}

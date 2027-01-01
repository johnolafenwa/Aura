//! Counts byte pairs of a text, the first step of a tokenizer.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let text = "the cat sat on the mat and the dog sat on the log. "
        .repeat(n as usize / 51 + 1)
        .into_bytes();
    let mut pairs = vec![0i64; 65536];
    for i in 0..text.len() - 1 {
        let pair = text[i] as usize * 256 + text[i + 1] as usize;
        pairs[pair] += 1;
    }
    let mut best = 0;
    let mut different = 0;
    for pair in 0..65536 {
        if pairs[pair] > 0 {
            different += 1;
        }
        if pairs[pair] > pairs[best] {
            best = pair;
        }
    }
    println!(
        "text_byte_table n={n} best={},{} count={} different={different}",
        best / 256,
        best % 256,
        pairs[best]
    );
}

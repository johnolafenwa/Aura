//! Compares lists of numbers and of texts with ==.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut rows: Vec<Vec<i64>> = Vec::new();
    let mut texts: Vec<Vec<String>> = Vec::new();
    for i in 0..n {
        rows.push((0..20).map(|k| (i % 7) * k % 5).collect());
        texts.push(vec![
            format!("t{}", i % 5),
            "same".to_string(),
            format!("u{}", i % 3),
        ]);
    }
    let mut same = 0;
    let mut alike = 0;
    for gap in 1..21 {
        for i in 0..n as usize - gap {
            if rows[i] == rows[i + gap] {
                same += 1;
            }
            if texts[i] == texts[i + gap] {
                alike += 1;
            }
        }
    }
    println!("list_equality n={n} same={same} alike={alike}");
}

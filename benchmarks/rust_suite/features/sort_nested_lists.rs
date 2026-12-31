//! Sorts each short list inside a longer list.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 17;
    let mut rows: Vec<Vec<i64>> = Vec::new();
    for _ in 0..n {
        let mut row = Vec::new();
        for _ in 0..24 {
            seed = step(seed);
            row.push(seed % 1000);
        }
        rows.push(row);
    }
    for row in &mut rows {
        row.sort();
    }
    let middle: i64 = rows.iter().map(|row| row[12]).sum();
    let backwards: Vec<i64> = rows
        .iter()
        .map(|row| {
            let mut row = row.clone();
            row.sort_by(|a, b| b.cmp(a));
            row[0]
        })
        .collect();
    println!(
        "sort_nested_lists n={n} middle={middle} top={}",
        backwards.iter().sum::<i64>()
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

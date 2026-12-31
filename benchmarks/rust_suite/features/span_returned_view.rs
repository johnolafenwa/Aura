//! Trims lists with a function that returns part of its input.
fn trimmed(values: &[i64]) -> &[i64] {
    let mut start = 0;
    let mut end = values.len();
    while start < end && values[start] == 0 {
        start += 1;
    }
    while end > start && values[end - 1] == 0 {
        end -= 1;
    }
    &values[start..end]
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut rows: Vec<Vec<i64>> = Vec::new();
    for i in 0..n / 20 + 1 {
        rows.push(
            (0..20)
                .map(|k| if k < i % 7 || k > 15 { 0 } else { k * i % 9 })
                .collect(),
        );
    }
    let mut kept = 0;
    let mut total = 0;
    for _ in 0..4 {
        for row in &rows {
            let part = trimmed(row);
            kept += part.len();
            for value in part {
                total += value;
            }
        }
    }
    println!("span_returned_view n={n} kept={kept} total={total}");
}

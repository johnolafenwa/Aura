//! Sorts a list with a hand-written recursive merge sort.
fn merge_sort(values: &[i64]) -> Vec<i64> {
    if values.len() <= 1 {
        return values.to_vec();
    }
    let middle = values.len() / 2;
    let left = merge_sort(&values[..middle].to_vec());
    let right = merge_sort(&values[middle..].to_vec());
    let mut out = Vec::new();
    let mut i = 0;
    let mut j = 0;
    while i < left.len() && j < right.len() {
        if left[i] <= right[j] {
            out.push(left[i]);
            i += 1;
        } else {
            out.push(right[j]);
            j += 1;
        }
    }
    out.extend(left[i..].to_vec());
    out.extend(right[j..].to_vec());
    out
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 29;
    let mut values = Vec::new();
    for _ in 0..n {
        seed = step(seed);
        values.push(seed % 100000);
    }
    let ordered = merge_sort(&values);
    let mut check = 0;
    for (i, value) in ordered.iter().enumerate() {
        check = (check * 31 + value * (i as i64 % 3)) % 1000000007;
    }
    println!(
        "sort_merge_recursive n={n} first={} last={} check={check}",
        ordered[0],
        ordered[ordered.len() - 1]
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

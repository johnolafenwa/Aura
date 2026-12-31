//! Passes parts of a list to functions without copying them.
fn total(values: &[i64]) -> i64 {
    let mut sum = 0;
    for value in values {
        sum += value;
    }
    sum
}

fn raise_all(values: &mut [i64], by: i64) {
    for value in values {
        *value += by;
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut values: Vec<i64> = (0..n).map(|i| i * 17 % 101).collect();
    let mut check = 0;
    for start in (0..n as usize - 15).step_by(16) {
        raise_all(&mut values[start..start + 8], start as i64 % 3);
        check += total(&values[start..start + 16]);
    }
    for start in (0..n as usize - 7).step_by(5) {
        check += total(&values[start..start + 7]);
    }
    println!("span_parameters n={n} check={check}");
}

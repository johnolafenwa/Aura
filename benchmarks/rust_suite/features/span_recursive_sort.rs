//! Sorts a list in place with quicksort on spans.
fn quicksort(values: &mut [i64]) {
    if values.len() < 2 {
        return;
    }
    values.swap(0, values.len() / 2);
    let pivot = values[0];
    let mut split = 0;
    for i in 1..values.len() {
        if values[i] < pivot {
            split += 1;
            values.swap(i, split);
        }
    }
    values.swap(0, split);
    quicksort(&mut values[..split]);
    quicksort(&mut values[split + 1..]);
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 11;
    let mut values = Vec::new();
    for _ in 0..n {
        seed = step(seed);
        values.push(seed);
    }
    quicksort(&mut values);
    let mut check = 0;
    let mut wrong = 0;
    for i in 1..n as usize {
        if values[i] < values[i - 1] {
            wrong += 1;
        }
        check = (check * 31 + values[i] % 1000) % 1000000007;
    }
    println!("span_recursive_sort n={n} wrong={wrong} check={check}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

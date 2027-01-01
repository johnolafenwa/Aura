//! Reads single elements of lists held inside enum values.
enum Value {
    Items(Vec<i64>),
    Single(i64),
}

fn read(value: &Value, at: i64) -> i64 {
    match value {
        Value::Items(items) => items[at as usize % items.len()],
        Value::Single(number) => *number,
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut values = Vec::new();
    for i in 0..8 {
        if i % 4 == 3 {
            values.push(Value::Single(i));
        } else {
            values.push(Value::Items((0..n).map(|k| (i + 1) * k % 1000).collect()));
        }
    }
    let mut seed = 11;
    let mut total = 0;
    for _ in 0..n * 20 {
        seed = step(seed);
        total += read(&values[(seed % 8) as usize], seed / 8);
    }
    println!("enum_list_payload_read n={n} total={total}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

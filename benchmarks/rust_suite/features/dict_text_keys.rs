//! Builds text keys with f-strings and looks them up again.
use std::collections::HashMap;

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut ages: HashMap<String, i64> = HashMap::new();
    for i in 0..n {
        ages.insert(format!("user-{}", i * 7 % n), i);
    }
    let mut total = 0;
    let mut missing = 0;
    for i in 0..n * 2 {
        let key = format!("user-{i}");
        if let Some(age) = ages.get(&key) {
            total += age;
        } else {
            missing += 1;
        }
    }
    println!(
        "dict_text_keys n={n} users={} total={total} missing={missing}",
        ages.len()
    );
}

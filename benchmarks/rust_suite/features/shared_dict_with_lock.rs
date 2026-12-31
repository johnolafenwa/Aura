//! Updates one dictionary from four tasks behind a lock.
use std::collections::HashMap;
use std::sync::Mutex;

fn add_counts(table: &Mutex<HashMap<i64, i64>>, start: i64, end: i64) {
    for i in start..end {
        let key = i * 7919 % 512;
        *table.lock().unwrap().entry(key).or_insert(0) += 1;
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let table = Mutex::new(HashMap::new());
    std::thread::scope(|scope| {
        for part in 0..4 {
            let table = &table;
            scope.spawn(move || add_counts(table, n * part / 4, n * (part + 1) / 4));
        }
    });
    let counts = table.lock().unwrap();
    let check: i64 = counts.iter().map(|(key, value)| key * value).sum();
    println!(
        "shared_dict_with_lock n={n} size={} check={check}",
        counts.len()
    );
}

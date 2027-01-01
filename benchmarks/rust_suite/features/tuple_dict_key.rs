//! Counts how often each (row, column) pair occurs.
use std::collections::HashMap;

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let side = ((n as f64).sqrt() as i64 / 2).max(1);
    let mut seed = 5;
    let mut cells: HashMap<(i64, i64), i64> = HashMap::new();
    for _ in 0..n {
        seed = step(seed);
        let cell = (seed % side, seed / 65536 % side);
        if let Some(count) = cells.get_mut(&cell) {
            *count += 1;
        } else {
            cells.insert(cell, 1);
        }
    }
    let mut diagonal = 0;
    for i in 0..side {
        if let Some(count) = cells.get(&(i, i)) {
            diagonal += count;
        }
    }
    let busiest = cells.values().copied().max().unwrap_or(0);
    println!(
        "tuple_dict_key n={n} cells={} busiest={busiest} diagonal={diagonal}",
        cells.len()
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

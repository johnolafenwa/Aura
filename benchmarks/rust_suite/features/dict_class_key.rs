//! Uses a small copy class as the key of a dictionary.
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Cell {
    x: i64,
    y: i64,
    layer: i64,
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let side = ((n as f64).sqrt() as i64 / 2).max(1);
    let mut seed = 89;
    let mut heat: HashMap<Cell, i64> = HashMap::new();
    for _ in 0..n {
        seed = step(seed);
        let cell = Cell {
            x: seed % side,
            y: seed / 4096 % side,
            layer: seed % 2,
        };
        *heat.entry(cell).or_insert(0) += seed % 10;
    }
    let mut total = 0;
    for i in 0..side {
        if let Some(value) = heat.get(&Cell {
            x: i,
            y: side - 1 - i,
            layer: 0,
        }) {
            total += value;
        }
    }
    println!("dict_class_key n={n} cells={} total={total}", heat.len());
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

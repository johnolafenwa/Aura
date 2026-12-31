//! Counts occupied neighbours in a set of (x, y) cells.
use std::collections::HashSet;

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let side = ((n as f64 * 2.0).sqrt() as i64).max(1);
    let mut seed = 3;
    let mut cells: HashSet<(i64, i64)> = HashSet::new();
    for _ in 0..n {
        seed = step(seed);
        cells.insert((seed % side, seed / 65536 % side));
    }
    let mut touching = 0;
    for &(x, y) in &cells {
        for dx in -1..2 {
            for dy in -1..2 {
                if (dx != 0 || dy != 0) && cells.contains(&(x + dx, y + dy)) {
                    touching += 1;
                }
            }
        }
    }
    println!(
        "tuple_set_neighbours n={n} cells={} touching={touching}",
        cells.len()
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

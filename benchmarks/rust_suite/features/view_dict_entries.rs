//! Changes dictionary values through views.
use std::collections::HashMap;

struct Series {
    points: Vec<f64>,
    peak: f64,
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut table: HashMap<String, Series> = HashMap::new();
    let names: Vec<String> = (0..50).map(|i| format!("s{i}")).collect();
    for name in &names {
        table.insert(
            name.clone(),
            Series {
                points: Vec::new(),
                peak: 0.0,
            },
        );
    }
    let mut seed = 13;
    for i in 0..n {
        seed = step(seed);
        let series = table.get_mut(&names[(i % 50) as usize]).unwrap();
        let value = (seed % 1000) as f64;
        series.points.push(value);
        series.peak = series.peak.max(value);
    }
    let mut total = 0.0;
    let mut points = 0;
    for name in &names {
        let series = &table[name];
        total += series.peak;
        points += series.points.len();
    }
    println!("view_dict_entries n={n} total={total:.1} points={points}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

//! Follows settings whose values are numbers, text or switches.
use std::collections::HashMap;

enum Setting {
    Number(i64),
    Text(String),
    Switch(bool),
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let names = n / 8 + 1;
    let mut table: HashMap<i64, Setting> = HashMap::new();
    let mut seed = 83;
    for _ in 0..n {
        seed = step(seed);
        let setting = match seed / 1024 % 3 {
            0 => Setting::Number(seed % 100),
            1 => Setting::Text(format!("text{}", seed % 50)),
            _ => Setting::Switch(seed % 2 == 0),
        };
        table.insert(seed % names, setting);
    }
    let mut total = 0;
    let mut letters = 0;
    let mut on = 0;
    for _ in 0..8 {
        for key in 0..names {
            match table.get(&key) {
                Some(Setting::Number(value)) => total += value,
                Some(Setting::Text(text)) => letters += text.len(),
                Some(Setting::Switch(true)) => on += 1,
                _ => {}
            }
        }
    }
    println!("dict_of_enums n={n} total={total} letters={letters} on={on}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

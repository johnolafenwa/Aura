//! Adds up a list whose elements are numbers or texts.
enum Cell {
    Number(i64),
    Text(String),
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut cells = Vec::new();
    let mut seed = 17;
    for _ in 0..n {
        seed = step(seed);
        cells.push(if seed % 3 == 0 {
            Cell::Text(format!("cell {}", seed % 100))
        } else {
            Cell::Number(seed % 1000)
        });
    }
    let mut total = 0;
    let mut letters = 0;
    for _ in 0..5 {
        for cell in &cells {
            match cell {
                Cell::Number(number) => total += number,
                Cell::Text(text) => letters += text.len(),
            }
        }
    }
    println!("union_number_or_text n={n} total={total} letters={letters}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

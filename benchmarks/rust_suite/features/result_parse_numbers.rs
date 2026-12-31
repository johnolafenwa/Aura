//! Reads numbers from text where some text is not a number.
fn total_of(line: &str) -> Result<i64, std::num::ParseIntError> {
    let mut total = 0;
    for part in line.split(',') {
        total += part.parse::<i64>()?;
    }
    Ok(total)
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let lines: Vec<String> = (0..n)
        .map(|i| format!("{i},{},{}", i % 91, if i % 11 == 0 { "x" } else { "7" }))
        .collect();
    let mut total = 0;
    let mut bad = 0;
    for line in &lines {
        match total_of(line) {
            Ok(value) => total += value,
            Err(_) => bad += 1,
        }
        total += line.parse().unwrap_or(1);
    }
    println!("result_parse_numbers n={n} total={total} bad={bad}");
}

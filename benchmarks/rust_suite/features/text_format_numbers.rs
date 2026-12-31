//! Formats numbers with widths, signs and decimals.
fn grouped(value: i64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut total = 0;
    let mut stars = 0;
    for i in 0..n {
        let value = (i * 37 % 10000) as f64 / 8.0;
        let line = format!(
            "{i:>8}|{value:.2}|{value:>12.3}|{i:06}|{i:x}|{}",
            grouped(i)
        );
        total += line.len();
        if line.ends_with('5') {
            stars += 1;
        }
    }
    println!("text_format_numbers n={n} total={total} stars={stars}");
}

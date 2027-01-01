//! Splits lines into fields and reads the numbers in them.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut lines = Vec::new();
    for i in 0..n {
        lines.push(format!("{i},{},x{i},{}.5", i * 7 % 1000, i % 13));
    }
    let text = lines.join("\n");
    let mut whole = 0;
    let mut real = 0.0;
    let mut bad = 0;
    for line in text.split('\n') {
        for field in line.split(',') {
            if let Ok(value) = field.parse::<i64>() {
                whole += value;
            } else if let Ok(value) = field.parse::<f64>() {
                real += value;
            } else {
                bad += 1;
            }
        }
    }
    println!("text_split_parse n={n} whole={whole} real={real:.1} bad={bad}");
}

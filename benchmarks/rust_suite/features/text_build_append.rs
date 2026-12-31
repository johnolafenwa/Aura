//! Builds one long text by adding short pieces.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut text = String::new();
    for i in 0..n {
        text += "ab";
        if i % 7 == 0 {
            text += "\n";
        }
    }
    let lines: Vec<String> = text.lines().map(|line| line.to_string()).collect();
    let longest = lines.iter().map(|line| line.len()).max().unwrap_or(0);
    println!(
        "text_build_append n={n} bytes={} lines={} longest={longest}",
        text.len(),
        lines.len()
    );
}

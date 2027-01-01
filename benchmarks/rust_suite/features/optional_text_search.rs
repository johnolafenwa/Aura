//! Reads text parts that may be missing.
fn value_of(line: &str) -> Option<String> {
    let rest = line.strip_prefix("key")?.to_string();
    let at = rest.find('=')?;
    Some(rest[at + 1..].to_string())
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut lines = Vec::new();
    for i in 0..n {
        lines.push(match i % 4 {
            0 => format!("other{i}"),
            1 => format!("key{i}"),
            _ => format!("key{i}=v{}", i * 3),
        });
    }
    let mut letters = 0;
    let mut missing = 0;
    for line in &lines {
        match value_of(line) {
            None => missing += 1,
            Some(value) => letters += value.len(),
        }
    }
    println!("optional_text_search n={n} letters={letters} missing={missing}");
}

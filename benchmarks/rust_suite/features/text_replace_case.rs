//! Cleans texts with a chain of string methods.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut total = 0;
    let mut found = 0;
    for i in 0..n {
        let raw = format!("  Item-{i} : Red Shoes, SIZE {}  ", i % 50);
        let clean = raw
            .trim()
            .to_string()
            .to_lowercase()
            .replace('-', " ")
            .replace("shoes", "boots");
        total += clean.len();
        if clean.contains("size 4") && clean.starts_with("item") {
            found += 1;
        }
        if clean.ends_with('9') {
            total += clean.to_uppercase().matches('O').count();
        }
    }
    println!("text_replace_case n={n} total={total} found={found}");
}

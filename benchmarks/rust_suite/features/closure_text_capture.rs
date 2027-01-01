//! Filters and changes texts with closures that hold texts.
fn starting(prefix: String) -> Box<dyn Fn(&str) -> bool> {
    Box::new(move |text| text.starts_with(&prefix))
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let names: Vec<String> = (0..n)
        .map(|i| format!("{}{i}", if i % 3 == 0 { "ab" } else { "cd" }))
        .collect();
    let ending = "7".to_string();
    let test = starting("ab".to_string());
    let kept: Vec<String> = names.iter().filter(|name| test(name)).cloned().collect();
    let chosen: Vec<String> = kept
        .iter()
        .filter(|name| name.ends_with(&ending))
        .cloned()
        .collect();
    let marked: Vec<String> = chosen.iter().map(|name| name.clone() + "!").collect();
    let letters: usize = marked.iter().map(|name| name.len()).sum();
    println!(
        "closure_text_capture n={n} kept={} marked={} letters={letters}",
        kept.len(),
        marked.len()
    );
}

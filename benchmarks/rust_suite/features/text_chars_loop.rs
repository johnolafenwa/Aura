//! Counts the characters of a text, some outside ASCII.
use std::collections::HashMap;

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let text = "naïve café, 12 apples; ".repeat(n as usize / 23 + 1);
    let mut counts: HashMap<String, i64> = HashMap::new();
    for letter in text.chars() {
        let letter = letter.to_string();
        if let Some(count) = counts.get_mut(&letter) {
            *count += 1;
        } else {
            counts.insert(letter, 1);
        }
    }
    let mut check = 0;
    for (letter, count) in &counts {
        check += letter.chars().next().unwrap() as i64 * count % 1009;
    }
    println!(
        "text_chars_loop n={n} letters={} different={} check={check}",
        text.chars().count(),
        counts.len()
    );
}

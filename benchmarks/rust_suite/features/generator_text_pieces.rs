//! Yields words from lines held by a generator.
fn words(lines: Vec<String>) -> impl Iterator<Item = String> {
    lines
        .into_iter()
        .flat_map(|line| line.split(' ').map(String::from).collect::<Vec<String>>())
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut lines = Vec::new();
    for i in 0..n / 4 + 1 {
        lines.push(format!("alpha b{i} gamma{} d", i % 10));
    }
    let mut count = 0;
    let mut letters = 0;
    for word in words(lines) {
        count += 1;
        if word.len() > 2 {
            letters += word.len();
        }
    }
    println!("generator_text_pieces n={n} words={count} letters={letters}");
}

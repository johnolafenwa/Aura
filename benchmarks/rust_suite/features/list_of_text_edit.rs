//! Replaces texts inside a list by longer ones.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut names: Vec<String> = (0..n / 8 + 1).map(|i| format!("n{i}")).collect();
    let mut seed = 13;
    for _ in 0..n {
        seed = step(seed);
        let at = (seed % names.len() as i64) as usize;
        if names[at].len() > 20 {
            names[at] = format!("n{}", seed % 100);
        } else {
            names[at] += "+";
        }
    }
    let mut letters = 0;
    let mut long = 0;
    for name in &names {
        letters += name.len();
        if name.ends_with("++") {
            long += 1;
        }
    }
    println!("list_of_text_edit n={n} letters={letters} long={long}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

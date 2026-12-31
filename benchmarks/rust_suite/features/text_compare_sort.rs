//! Sorts texts that share long beginnings, then compares neighbours.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 11;
    let mut names = Vec::new();
    for _ in 0..n {
        seed = step(seed);
        names.push(format!(
            "/models/layers/{}/weights/{}",
            seed % 40,
            seed / 64 % 1000
        ));
    }
    names.sort();
    let mut repeats = 0;
    let mut folders = 1;
    for i in 1..n as usize {
        if names[i] == names[i - 1] {
            repeats += 1;
        }
        if names[i].as_str() > "/models/layers/3" && names[i - 1].as_str() <= "/models/layers/3" {
            folders += i;
        }
    }
    println!(
        "text_compare_sort n={n} repeats={repeats} folders={folders} last={}",
        names[names.len() - 1]
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}

//! Walks two generators together and counts positions.
fn ups(count: i64) -> impl Iterator<Item = i64> {
    (0..count).map(|i| i % 97)
}

fn downs(count: i64) -> impl Iterator<Item = i64> {
    (0..count).map(move |i| (count - i) % 89)
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut dot = 0;
    for (a, b) in ups(n).zip(downs(n)) {
        dot += a * b;
    }
    let mut moment = 0;
    for (i, a) in (1..).zip(ups(n)) {
        moment += i % 10 * a;
    }
    println!("iterator_zip_generators n={n} dot={dot} moment={moment}");
}

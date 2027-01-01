//! Yields objects one by one from a generator.
struct Row {
    id: i64,
    name: String,
}

fn rows(count: i64) -> impl Iterator<Item = Row> {
    (0..count).map(|i| Row {
        id: i,
        name: format!("row{}", i % 100),
    })
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut total = 0;
    let mut letters = 0;
    for row in rows(n) {
        total += row.id % 7;
        letters += row.name.len();
    }
    println!("generator_of_objects n={n} total={total} letters={letters}");
}

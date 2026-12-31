//! Builds lists with two loops inside one comprehension.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let pairs: Vec<i64> = (0..n)
        .filter(|a| a % 2 == 1)
        .flat_map(|a| {
            (0..100)
                .filter(move |b| (a + b) % 3 == 0)
                .map(move |b| a * b)
        })
        .collect();
    let table: Vec<Vec<i64>> = (0..n)
        .map(|row| (0..50).map(|column| row * column % 10).collect())
        .collect();
    let sums: Vec<i64> = table.iter().map(|row| row.iter().sum()).collect();
    println!(
        "comprehension_nested n={n} pairs={} total={} table={}",
        pairs.len(),
        pairs.iter().sum::<i64>(),
        sums.iter().sum::<i64>()
    );
}

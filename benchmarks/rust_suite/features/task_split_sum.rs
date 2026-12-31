//! Splits a sum over four tasks and joins the parts.
fn part_sum(start: i64, end: i64) -> i64 {
    let mut total = 0;
    for i in start..end {
        total += i * i % 1009 ^ i % 17;
    }
    total
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let total: i64 = std::thread::scope(|scope| {
        let tasks: Vec<_> = (0..4)
            .map(|part| scope.spawn(move || part_sum(n * part / 4, n * (part + 1) / 4)))
            .collect();
        tasks.into_iter().map(|task| task.join().unwrap()).sum()
    });
    println!("task_split_sum n={n} total={total}");
}

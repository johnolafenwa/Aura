//! Starts many short tasks in groups, as a request server does.
fn handle(id: i64, size: i64) -> (i64, f64) {
    let mut total = 0.0;
    for i in 0..size {
        total += (id * i % 11) as f64;
    }
    (id, total)
}

async fn serve(n: i64) -> (i64, f64) {
    let mut check = 0.0;
    let mut done = 0;
    for start in (0..n).step_by(64) {
        let end = (start + 64).min(n);
        let tasks: Vec<_> = (start..end)
            .map(|i| tokio::spawn(async move { handle(i, 200 + i % 50) }))
            .collect();
        for task in tasks {
            let (id, total) = task.await.unwrap();
            check += total * (id % 3) as f64;
            done += 1;
        }
    }
    (done, check)
}

#[tokio::main]
pub async fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let (done, check) = tokio::spawn(serve(n)).await.unwrap();
    println!("task_many_small n={n} done={done} check={check:.1}");
}

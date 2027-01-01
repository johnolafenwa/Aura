//! Sends jobs through a queue to workers and collects the results.
struct Job {
    id: i64,
    values: Vec<i64>,
}

async fn pipeline(n: i64) -> i64 {
    let (jobs, waiting) = async_channel::bounded::<Job>(64);
    let (results, done) = async_channel::bounded::<i64>(64);
    for _ in 0..3 {
        let waiting = waiting.clone();
        let results = results.clone();
        tokio::spawn(async move {
            while let Ok(job) = waiting.recv().await {
                let value = job.values.iter().sum::<i64>() * (job.id % 5);
                results.send(value).await.unwrap();
            }
        });
    }
    let collector = tokio::spawn(async move {
        let mut total = 0;
        for _ in 0..n {
            total += done.recv().await.unwrap();
        }
        total
    });
    for i in 0..n {
        let values = vec![i, i + 1, i % 7];
        jobs.send(Job { id: i, values }).await.unwrap();
    }
    jobs.close();
    collector.await.unwrap()
}

#[tokio::main]
pub async fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let total = tokio::spawn(pipeline(n)).await.unwrap();
    println!("queue_worker_pipeline n={n} total={total}");
}

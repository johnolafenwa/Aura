//! Sends jobs through a queue to workers and collects the results.
use std::sync::mpsc::sync_channel;
use std::sync::{Arc, Mutex};

struct Job {
    id: i64,
    values: Vec<i64>,
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let (jobs, waiting) = sync_channel::<Job>(64);
    let (results, done) = sync_channel::<i64>(64);
    let waiting = Arc::new(Mutex::new(waiting));
    for _ in 0..3 {
        let waiting = waiting.clone();
        let results = results.clone();
        std::thread::spawn(move || loop {
            let job = waiting.lock().unwrap().recv();
            match job {
                Ok(job) => results
                    .send(job.values.iter().sum::<i64>() * (job.id % 5))
                    .unwrap(),
                Err(_) => break,
            }
        });
    }
    let collector = std::thread::spawn(move || done.iter().take(n as usize).sum::<i64>());
    for i in 0..n {
        jobs.send(Job {
            id: i,
            values: vec![i, i + 1, i % 7],
        })
        .unwrap();
    }
    drop(jobs);
    println!(
        "queue_worker_pipeline n={n} total={}",
        collector.join().unwrap()
    );
}

//! Starts many short tasks in groups, as a request server does.
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};

fn handle(id: i64, size: i64) -> (i64, f64) {
    let mut total = 0.0;
    for i in 0..size {
        total += (id * i % 11) as f64;
    }
    (id, total)
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let (jobs, waiting) = channel::<(i64, i64)>();
    let (results, done_jobs) = channel();
    let waiting = Arc::new(Mutex::new(waiting));
    for _ in 0..std::thread::available_parallelism().map_or(4, |count| count.get()) {
        let waiting = waiting.clone();
        let results = results.clone();
        std::thread::spawn(move || loop {
            let job = waiting.lock().unwrap().recv();
            match job {
                Ok((id, size)) => results.send(handle(id, size)).unwrap(),
                Err(_) => break,
            }
        });
    }
    let mut check = 0.0;
    let mut done = 0;
    for start in (0..n).step_by(64) {
        let end = (start + 64).min(n);
        for i in start..end {
            jobs.send((i, 200 + i % 50)).unwrap();
        }
        for _ in start..end {
            let (id, total) = done_jobs.recv().unwrap();
            check += total * (id % 3) as f64;
            done += 1;
        }
    }
    println!("task_many_small n={n} done={done} check={check:.1}");
}

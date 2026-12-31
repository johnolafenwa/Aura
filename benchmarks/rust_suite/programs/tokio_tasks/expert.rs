//! Starts, switches and wakes many small tasks: the spawn_many, yield_many and
//! ping_pong jobs of Tokio's scheduler benchmarks. A plain list of join handles
//! costs less than a join set or a shared counter, and a pair talks over one-shot
//! channels.
use std::future::Future;
use tokio::sync::oneshot;
use tokio::task::yield_now;

const YIELDERS: i64 = 200;

fn mix(value: i64) -> i64 {
    (value * 48271 + 11) % 2147483647
}

async fn run<F: Future<Output = i64> + Send + 'static>(count: i64, job: impl Fn(i64) -> F) -> i64 {
    let tasks: Vec<_> = (0..count).map(|i| tokio::spawn(job(i))).collect();
    let mut sum = 0;
    for task in tasks {
        sum += task.await.unwrap();
    }
    sum
}

async fn yielder(seed: i64, rounds: i64) -> i64 {
    let mut value = seed;
    for _ in 0..rounds {
        value = mix(value);
        yield_now().await;
    }
    value
}

async fn ping(seed: i64) -> i64 {
    let (request, requested) = oneshot::channel();
    let (reply, replied) = oneshot::channel();
    tokio::spawn(async move {
        let _ = reply.send(mix(requested.await.unwrap()));
    });
    request.send(seed).unwrap();
    replied.await.unwrap()
}

#[tokio::main]
async fn main() {
    let n: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let (rounds, pairs) = (n / 100, n / 10);
    let spawn_sum = run(n, |i| async move { mix(i) }).await;
    let yield_sum = run(YIELDERS, |i| yielder(i, rounds)).await;
    let ping_sum = run(pairs, ping).await;
    println!(
        "tokio_tasks spawned={n} spawn_sum={spawn_sum} rounds={rounds} yield_sum={yield_sum} pairs={pairs} ping_sum={ping_sum}"
    );
}

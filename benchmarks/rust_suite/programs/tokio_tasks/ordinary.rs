//! Starts, switches and wakes many small tasks: the spawn_many, yield_many and
//! ping_pong jobs of Tokio's scheduler benchmarks, written with join sets and
//! channels.
use tokio::sync::mpsc;
use tokio::task::{yield_now, JoinSet};

const YIELDERS: i64 = 200;

fn mix(value: i64) -> i64 {
    (value * 48271 + 11) % 2147483647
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
    let (request, mut requests) = mpsc::channel(1);
    let (reply, mut replies) = mpsc::channel(1);
    let partner = tokio::spawn(async move {
        let value = requests.recv().await.unwrap();
        reply.send(mix(value)).await.unwrap();
    });
    request.send(seed).await.unwrap();
    let value = replies.recv().await.unwrap();
    partner.await.unwrap();
    value
}

async fn total(mut tasks: JoinSet<i64>) -> i64 {
    let mut sum = 0;
    while let Some(value) = tasks.join_next().await {
        sum += value.unwrap();
    }
    sum
}

#[tokio::main]
async fn main() {
    let n: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut tasks = JoinSet::new();
    for i in 0..n {
        tasks.spawn(async move { mix(i) });
    }
    let spawn_sum = total(tasks).await;
    let rounds = n / 100;
    let mut tasks = JoinSet::new();
    for i in 0..YIELDERS {
        tasks.spawn(yielder(i, rounds));
    }
    let yield_sum = total(tasks).await;
    let pairs = n / 10;
    let mut tasks = JoinSet::new();
    for i in 0..pairs {
        tasks.spawn(ping(i));
    }
    let ping_sum = total(tasks).await;
    println!(
        "tokio_tasks spawned={n} spawn_sum={spawn_sum} rounds={rounds} yield_sum={yield_sum} pairs={pairs} ping_sum={ping_sum}"
    );
}

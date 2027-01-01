//! Synchronized depots on a circular route. Each transfer arrives one
//! tick after departure, independently of which task runs first.
use tokio::sync::mpsc::{channel, Receiver, Sender};

const HUBS: usize = 12;

async fn hub(
    i: u64,
    ticks: usize,
    mut incoming: Receiver<u64>,
    outgoing: Sender<u64>,
) -> (u64, u64, u64) {
    let mut waiting = 13 * i;
    let mut state = i + 17;
    let limit = 6 + i % 3;
    let (mut delivered, mut delay) = (0, 0);
    for _ in 0..ticks {
        state = (state * 48271 + 11) % 2147483647;
        waiting += state % 8;
        let local = waiting.min(state / 8 % 9);
        delivered += local;
        waiting -= local;
        let transfer = waiting.min(limit);
        waiting -= transfer;
        delay += waiting;
        outgoing.send(transfer).await.unwrap();
        waiting += incoming.recv().await.unwrap();
    }
    (delivered, delay, waiting)
}

async fn run() {
    let ticks = std::env::args().nth(1).unwrap().parse().unwrap();
    let (mut links, receivers): (Vec<_>, Vec<_>) = (0..HUBS).map(|_| channel(1)).unzip();
    links.rotate_left(1);
    let workers: Vec<_> = receivers
        .into_iter()
        .zip(links)
        .enumerate()
        .map(|(i, (rx, tx))| tokio::spawn(hub(i as u64, ticks, rx, tx)))
        .collect();
    let (mut delivered, mut delay, mut in_transit, mut audit) = (0, 0, 0, 0);
    for (i, h) in workers.into_iter().enumerate() {
        let (arrived, held, backlog) = h.await.unwrap();
        delivered += arrived;
        delay += held;
        in_transit += backlog;
        audit += (i as u64 + 1) * backlog;
    }
    println!("fleet_exchange ticks={ticks} delivered={delivered} delay={delay} in_transit={in_transit} audit={audit}");
}

#[tokio::main]
async fn main() {
    // A task of its own runs on a worker, which is quicker than running in `main`.
    tokio::spawn(run()).await.unwrap()
}

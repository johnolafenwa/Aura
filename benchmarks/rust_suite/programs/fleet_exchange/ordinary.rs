//! Synchronized depots on a circular route. Each transfer arrives one
//! tick after departure, independently of which task runs first.
use std::{
    sync::mpsc::{sync_channel, Receiver, SyncSender},
    thread,
};

const HUBS: usize = 12;

fn hub(
    i: u64,
    ticks: usize,
    incoming: Receiver<u64>,
    outgoing: SyncSender<u64>,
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
        outgoing.send(transfer).unwrap();
        waiting += incoming.recv().unwrap();
    }
    (delivered, delay, waiting)
}

fn main() {
    let ticks = std::env::args().nth(1).unwrap().parse().unwrap();
    let (mut links, receivers): (Vec<_>, Vec<_>) = (0..HUBS).map(|_| sync_channel(1)).unzip();
    links.rotate_left(1);
    let workers: Vec<_> = receivers
        .into_iter()
        .zip(links)
        .enumerate()
        .map(|(i, (rx, tx))| thread::spawn(move || hub(i as u64, ticks, rx, tx)))
        .collect();
    let (mut delivered, mut delay, mut in_transit, mut audit) = (0, 0, 0, 0);
    for (i, h) in workers.into_iter().enumerate() {
        let (arrived, held, backlog) = h.join().unwrap();
        delivered += arrived;
        delay += held;
        in_transit += backlog;
        audit += (i as u64 + 1) * backlog;
    }
    println!("fleet_exchange ticks={ticks} delivered={delivered} delay={delay} in_transit={in_transit} audit={audit}");
}

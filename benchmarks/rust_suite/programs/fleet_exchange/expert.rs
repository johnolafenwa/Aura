//! Each thread simulates three adjacent depots. It only exchanges freight
//! at the boundary of its territory. The dependency cycle itself bounds
//! how many messages may be pending, so sends never need to wait for space.
use std::{
    sync::mpsc::{channel, Receiver, Sender},
    thread,
};

fn territory(
    first: u64,
    ticks: usize,
    input: Receiver<u64>,
    output: Sender<u64>,
) -> (u64, u64, u64, u64) {
    let mut state: [u64; 3] = std::array::from_fn(|i| first + i as u64 + 17);
    let mut waiting: [u64; 3] = std::array::from_fn(|i| (first + i as u64) * 13);
    let (mut delivered, mut delay) = (0, 0);
    for _ in 0..ticks {
        let mut cargo = [0; 3];
        for i in (0..3).rev() {
            state[i] = (state[i] * 48271 + 11) % 2147483647;
            let ready = waiting[i] + state[i] % 8;
            let local = ready.min(state[i] / 8 % 9);
            delivered += local;
            cargo[i] = (ready - local).min(6 + i as u64);
            waiting[i] = ready - local - cargo[i];
            delay += waiting[i];
            if i == 2 {
                output.send(cargo[i]).unwrap()
            }
        }
        waiting[2] += cargo[1];
        waiting[1] += cargo[0];
        waiting[0] += input.recv().unwrap();
    }
    let audit = waiting
        .iter()
        .enumerate()
        .map(|(i, q)| (first + i as u64 + 1) * q)
        .sum();
    (delivered, delay, waiting.iter().sum(), audit)
}

fn main() {
    let ticks = std::env::args().nth(1).unwrap().parse().unwrap();
    let (mut senders, receivers): (Vec<_>, Vec<_>) = (0..4).map(|_| channel()).unzip();
    senders.rotate_left(1);
    let workers: Vec<_> = receivers
        .into_iter()
        .zip(senders)
        .enumerate()
        .map(|(i, (rx, tx))| thread::spawn(move || territory(i as u64 * 3, ticks, rx, tx)))
        .collect();
    let (mut delivered, mut delay, mut in_transit, mut audit) = (0, 0, 0, 0);
    for worker in workers {
        let (arrived, held, backlog, checksum) = worker.join().unwrap();
        delivered += arrived;
        delay += held;
        in_transit += backlog;
        audit += checksum;
    }
    println!("fleet_exchange ticks={ticks} delivered={delivered} delay={delay} in_transit={in_transit} audit={audit}");
}

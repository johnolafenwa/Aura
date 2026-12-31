//! Each update fits in two bytes. The router batches per shard so the
//! owners can process independent local arrays without per-order wakeups.
use std::{sync::mpsc, thread};
const SHARDS: usize = 8;
const BATCH: usize = 2048;

fn warehouse(index: usize, batches: mpsc::Receiver<Vec<(u8, i8)>>) -> (u64, u64, u64, u64) {
    let mut stock = [15i32; 128];
    let (mut sold, mut rejected) = (0, 0);
    for batch in batches {
        for (shelf, change) in batch {
            let quantity = &mut stock[shelf as usize];
            let next = *quantity + change as i32;
            if next < 0 {
                rejected += 1
            } else {
                *quantity = next;
                sold += (-change).max(0) as u64;
            }
        }
    }
    let mut remaining = 0;
    let mut audit = 0;
    for (shelf, quantity) in stock.into_iter().enumerate() {
        remaining += quantity as u64;
        audit += (shelf * SHARDS + index + 1) as u64 * quantity as u64;
    }
    (sold, rejected, remaining, audit)
}

fn main() {
    let events: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut lanes = Vec::new();
    let mut workers = Vec::new();
    for i in 0..SHARDS {
        let (tx, rx) = mpsc::sync_channel(4);
        lanes.push(tx);
        workers.push(thread::spawn(move || warehouse(i, rx)));
    }
    let mut buffers: [Vec<_>; SHARDS] = std::array::from_fn(|_| Vec::with_capacity(BATCH));
    let mut state = 17u64;
    for _ in 0..events {
        state = (state * 48271 + 11) % 2147483647;
        let sku = state as usize % 1024;
        state = (state * 48271 + 11) % 2147483647;
        let shard = sku % SHARDS;
        let change = if state % 5 == 0 {
            15
        } else {
            -1 - (state % 7) as i8
        };
        buffers[shard].push(((sku / SHARDS) as u8, change));
        if buffers[shard].len() == BATCH {
            let batch = std::mem::replace(&mut buffers[shard], Vec::with_capacity(BATCH));
            lanes[shard].send(batch).unwrap();
        }
    }
    for (lane, batch) in lanes.into_iter().zip(buffers) {
        lane.send(batch).unwrap()
    }
    let (mut sold, mut rejected, mut stock, mut audit) = (0, 0, 0, 0);
    for owner in workers {
        let (sales, denied, remaining, checksum) = owner.join().unwrap();
        sold += sales;
        rejected += denied;
        stock += remaining;
        audit += checksum;
    }
    println!("inventory_shards events={events} sold={sold} rejected={rejected} stock={stock} audit={audit}");
}

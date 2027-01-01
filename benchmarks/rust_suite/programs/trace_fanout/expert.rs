//! Thresholds are nested. Publish the highest matching level as one byte.
//! Subscribers share immutable batches and keep burst state across batches.
use std::{
    sync::{
        mpsc::{sync_channel, Receiver},
        Arc,
    },
    thread,
};
const BLOCK: usize = 8192;

fn watch(level: u8, batches: Receiver<Arc<[u8]>>) -> (u64, u64, u64) {
    let (mut hits, mut run, mut peak) = (0u64, 0u64, 0u64);
    for batch in batches {
        for &maximum in batch.iter() {
            let matched = maximum >= level;
            hits += u64::from(matched);
            run = if matched { run + 1 } else { 0 };
            peak = peak.max(run);
        }
    }
    (hits, peak, u64::from(level) * (hits + peak * 100000000))
}

fn main() {
    let events: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut streams = Vec::new();
    let mut workers = Vec::new();
    for level in 1..=6 {
        let (tx, rx) = sync_channel(4);
        streams.push(tx);
        workers.push(thread::spawn(move || watch(level, rx)));
    }
    let mut state = 17u64;
    let mut batch = Vec::with_capacity(BLOCK);
    for first in (0..events).step_by(BLOCK) {
        batch.clear();
        for _ in 0..BLOCK.min(events - first) {
            state = (state * 48271 + 11) % 2147483647;
            let severity = state % 8;
            let latency_level = state / 800 % 10;
            batch.push(severity.min(latency_level) as u8);
        }
        let shared: Arc<[u8]> = Arc::from(batch.as_slice());
        for stream in &streams {
            stream.send(shared.clone()).unwrap()
        }
    }
    drop(streams);
    let (mut alerts, mut longest, mut audit) = (0, 0, 0);
    for policy in workers {
        let (hits, peak, checksum) = policy.join().unwrap();
        alerts += hits;
        longest = longest.max(peak);
        audit += checksum;
    }
    println!("trace_fanout events={events} alerts={alerts} longest={longest} audit={audit}");
}

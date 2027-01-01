//! Multicast traces to six bounded subscriber queues. Each policy tracks
//! the length of the longest consecutive burst that matches it.
use tokio::sync::mpsc::{channel, Receiver};

#[derive(Clone, Copy)]
struct Trace {
    severity: u64,
    latency: u64,
}

async fn watch(level: u64, mut events: Receiver<Trace>) -> (u64, u64, u64) {
    let threshold = 100 * level;
    let (mut hits, mut consecutive, mut peak) = (0, 0, 0);
    while let Some(event) = events.recv().await {
        if event.severity >= level && event.latency >= threshold {
            hits += 1;
            consecutive += 1;
            peak = peak.max(consecutive);
        } else {
            consecutive = 0
        }
    }
    (hits, peak, level * (hits + peak * 100000000))
}

async fn run() {
    let events: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut streams = Vec::new();
    let mut workers = Vec::new();
    for level in 1..=6 {
        let (tx, rx) = channel(256);
        streams.push(tx);
        workers.push(tokio::spawn(watch(level, rx)));
    }
    let mut state = 17u64;
    for _ in 0..events {
        state = (state * 48271 + 11) % 2147483647;
        let event = Trace {
            severity: state % 8,
            latency: state / 8 % 1000,
        };
        for stream in &streams {
            stream.send(event).await.unwrap()
        }
    }
    drop(streams);
    let (mut alerts, mut longest, mut audit) = (0, 0, 0);
    for policy in workers {
        let (hits, peak, checksum) = policy.await.unwrap();
        alerts += hits;
        longest = longest.max(peak);
        audit += checksum;
    }
    println!("trace_fanout events={events} alerts={alerts} longest={longest} audit={audit}");
}

#[tokio::main]
async fn main() {
    // A task of its own runs on a worker, which is quicker than running in `main`.
    tokio::spawn(run()).await.unwrap()
}

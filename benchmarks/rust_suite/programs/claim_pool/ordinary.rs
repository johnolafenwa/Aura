//! Eight adjusters consume a bounded queue of policies. Each accumulates its
//! own totals, so the work assignment may vary without changing the payout.
use std::{
    sync::{mpsc, Arc, Mutex},
    thread,
};

fn adjust(jobs: Arc<Mutex<mpsc::Receiver<u64>>>) -> (u64, u64, u64) {
    let (mut losses, mut severe, mut paid) = (0, 0, 0);
    loop {
        let next = jobs.lock().unwrap().recv();
        let Ok(policy) = next else { break };
        let mut state = policy + 17;
        let mut loss = 0;
        for _ in 0..365 {
            state = (state * 48271 + 11) % 2147483647;
            if state % 997 < 6 {
                loss += state / 997 % 25000 + 100
            }
        }
        losses += loss;
        if loss > 50000 {
            severe += 1
        }
        paid += loss.saturating_sub(2500).min(50000);
    }
    (losses, severe, paid)
}

fn main() {
    let policies = std::env::args().nth(1).unwrap().parse().unwrap();
    let (tx, rx) = mpsc::sync_channel(256);
    let queue = Arc::new(Mutex::new(rx));
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let jobs = queue.clone();
            thread::spawn(move || adjust(jobs))
        })
        .collect();
    for policy in 0..policies {
        tx.send(policy).unwrap()
    }
    drop(tx);
    let (mut losses, mut severe, mut paid) = (0, 0, 0);
    for h in handles {
        let (total, large, payout) = h.join().unwrap();
        losses += total;
        severe += large;
        paid += payout;
    }
    println!("claim_pool policies={policies} losses={losses} severe={severe} paid={paid}");
}

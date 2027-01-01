//! Eight adjusters consume a bounded queue of policies. Each accumulates its
//! own totals, so the work assignment may vary without changing the payout.
use async_channel::Receiver;

async fn adjust(jobs: Receiver<u64>) -> (u64, u64, u64) {
    let (mut losses, mut severe, mut paid) = (0, 0, 0);
    while let Ok(policy) = jobs.recv().await {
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

async fn run() {
    let policies = std::env::args().nth(1).unwrap().parse().unwrap();
    let (tx, rx) = async_channel::bounded(256);
    let handles: Vec<_> = (0..8).map(|_| tokio::spawn(adjust(rx.clone()))).collect();
    for policy in 0..policies {
        tx.send(policy).await.unwrap()
    }
    drop(tx);
    let (mut losses, mut severe, mut paid) = (0, 0, 0);
    for h in handles {
        let (total, large, payout) = h.await.unwrap();
        losses += total;
        severe += large;
        paid += payout;
    }
    println!("claim_pool policies={policies} losses={losses} severe={severe} paid={paid}");
}

#[tokio::main]
async fn main() {
    // A task of its own runs on a worker, which is quicker than running in `main`.
    tokio::spawn(run()).await.unwrap()
}

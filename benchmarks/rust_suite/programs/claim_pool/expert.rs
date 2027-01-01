//! Claim 512 policies at a time. Interleaving independent paths hides the
//! loop-carried dependency in one policy's random stream.
use std::{
    sync::atomic::{AtomicUsize, Ordering},
    thread,
};

fn adjust(next: &AtomicUsize, n: usize) -> (u64, u64, u64) {
    let (mut losses, mut severe, mut paid) = (0, 0, 0);
    loop {
        let start = next.fetch_add(512, Ordering::Relaxed);
        if start >= n {
            break;
        }
        for first in (start..n.min(start + 512)).step_by(8) {
            let mut states: [u64; 8] = std::array::from_fn(|i| (first + i + 17) as u64);
            let mut totals = [0u32; 8];
            for _ in 0..365 {
                for v in &mut states {
                    // 2^31 is congruent to one modulo 2^31 - 1.
                    const M: u64 = 2147483647;
                    let value = *v * 48271 + 11;
                    let folded = (value & M) + (value >> 31);
                    *v = if folded >= M { folded - M } else { folded };
                }
                for (state, total) in states.iter().zip(&mut totals) {
                    let x = *state as u32;
                    if x % 997 < 6 {
                        *total += x / 997 % 25000 + 100;
                    }
                }
            }
            for &loss in &totals[..8.min(n - first)] {
                losses += u64::from(loss);
                severe += u64::from(loss > 50000);
                paid += u64::from(loss.saturating_sub(2500).min(50000));
            }
        }
    }
    (losses, severe, paid)
}
fn main() {
    let policies: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let next = AtomicUsize::new(0);
    let count = thread::available_parallelism().unwrap().get();
    let (mut losses, mut severe, mut paid) = (0, 0, 0);
    thread::scope(|scope| {
        let workers: Vec<_> = (0..count)
            .map(|_| scope.spawn(|| adjust(&next, policies)))
            .collect();
        for worker in workers {
            let (loss, high, payout) = worker.join().unwrap();
            losses += loss;
            severe += high;
            paid += payout;
        }
    });
    println!("claim_pool policies={policies} losses={losses} severe={severe} paid={paid}");
}

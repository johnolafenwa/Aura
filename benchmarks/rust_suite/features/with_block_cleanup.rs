//! Opens and closes a small resource object in a loop.
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

struct Slot {
    used: Arc<AtomicI64>,
    size: i64,
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.used.fetch_sub(self.size, Ordering::SeqCst);
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let used = Arc::new(AtomicI64::new(0));
    let mut peak = 0;
    let mut total = 0;
    for i in 0..n {
        let slot = Slot {
            used: used.clone(),
            size: i % 9,
        };
        let now = slot.used.fetch_add(slot.size, Ordering::SeqCst) + slot.size;
        peak = peak.max(now);
        total += now;
    }
    println!(
        "with_block_cleanup n={n} peak={peak} total={total} left={}",
        used.load(Ordering::SeqCst)
    );
}

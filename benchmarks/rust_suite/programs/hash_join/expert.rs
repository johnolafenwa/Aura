//! Joins orders to customers with hashbrown, its fast default hash and a table
//! sized up front.
use hashbrown::HashMap;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn main() {
    let orders: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let customers = orders / 8 + 1;
    let mut rng = Rng { state: 29 };
    let mut regions: HashMap<i64, i64> = HashMap::with_capacity(customers as usize);
    for id in 0..customers {
        regions.insert(id * 7919, rng.next() % 1000);
    }
    let mut totals: HashMap<i64, (i64, i64)> = HashMap::with_capacity(1000);
    let mut missed = 0;
    for _ in 0..orders {
        let key = rng.next() % (customers + customers / 4) * 7919;
        let amount = rng.next() % 10000;
        match regions.get(&key) {
            Some(region) => {
                let entry = totals.entry(*region).or_insert((0, 0));
                entry.0 += 1;
                entry.1 += amount;
            }
            None => missed += 1,
        }
    }
    let matched: i64 = totals.values().map(|entry| entry.0).sum();
    let amount: i64 = totals.values().map(|entry| entry.1).sum();
    let best = totals.values().map(|entry| entry.1).max().unwrap_or(0);
    println!(
        "hash_join orders={orders} regions={} matched={matched} missed={missed} amount={amount} best={best}",
        totals.len()
    );
}

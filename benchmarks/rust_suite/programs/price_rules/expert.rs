//! Works out prices with rules kept as plain numbers, applied to eight orders at a time
//! without a branch.
const LANES: usize = 8;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// An order passes when it has the cents and the items. Its price then loses `percent`,
/// and after that `off`.
struct Rule {
    least_cents: i32,
    least_items: i32,
    members_only: i32,
    percent: f64,
    off: i32,
}

#[derive(Default)]
struct Batch {
    cents: [i32; LANES],
    items: [i32; LANES],
    member: [i32; LANES],
    used: usize,
}

fn total(batch: &Batch, rules: &[Rule]) -> i64 {
    let mut prices = batch.cents;
    for rule in rules {
        for lane in 0..LANES {
            let passes = (batch.cents[lane] >= rule.least_cents)
                & (batch.items[lane] >= rule.least_items)
                & (batch.member[lane] >= rule.members_only);
            // Hundredths of a cent are exact in a float, and the cast drops the rest.
            let lower = (prices[lane] as f64 * rule.percent / 100.0) as i32;
            let changed = (lower - rule.off).max(0);
            prices[lane] = if passes { changed } else { prices[lane] };
        }
    }
    prices[..batch.used].iter().map(|&price| price as i64).sum()
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 227 };
    let any = Rule {
        least_cents: 0,
        least_items: 0,
        members_only: 0,
        percent: 100.0,
        off: 0,
    };
    let mut rules = vec![Rule {
        members_only: 1,
        percent: 95.0,
        ..any
    }];
    for i in 0..12 {
        let step = (rng.next() % 9 + 1) as i32;
        rules.push(if i % 2 == 0 {
            Rule {
                least_cents: step * 10000,
                percent: 100.0 - step as f64,
                ..any
            }
        } else {
            Rule {
                least_items: step * 2,
                off: step * 25,
                ..any
            }
        });
    }
    let mut counts = [0u8; 1000];
    let mut full = 0;
    let mut paid = 0;
    let mut free = 0;
    let mut batch = Batch::default();
    for _ in 0..count {
        let customer = (rng.next() % 1000) as usize;
        let items = 1 + rng.next() % 20;
        let cents = 500 + rng.next() % 100000;
        let member = rng.next() % 3 == 0;
        full += cents;
        counts[customer] += 1;
        if counts[customer] == 10 {
            counts[customer] = 0;
            free += 1;
            continue;
        }
        batch.items[batch.used] = items as i32;
        batch.cents[batch.used] = cents as i32;
        batch.member[batch.used] = member as i32;
        batch.used += 1;
        if batch.used == LANES {
            paid += total(&batch, &rules);
            batch.used = 0;
        }
    }
    paid += total(&batch, &rules);
    println!("price_rules count={count} full={full} paid={paid} free={free}");
}

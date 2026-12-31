//! Sorts orders four ways: by their own order, by a key, by several keys, and by a rule.
use std::cmp::Reverse;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Order {
    priority: i64,
    customer: String,
    cents: i64,
    id: i64,
}

fn make_orders(count: i64, rng: &mut Rng) -> Vec<Order> {
    (0..count)
        .map(|id| Order {
            priority: rng.next() % 5,
            customer: format!("customer-{}", rng.next() % (count / 10 + 1)),
            cents: rng.next() % 1000000,
            id,
        })
        .collect()
}

fn checksum(orders: &[Order]) -> i64 {
    let mut sum = 0;
    for order in orders {
        sum = (sum * 31 + order.id) % 1000000007;
    }
    sum
}

fn main() {
    let count: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 173 };
    let mut orders = make_orders(count, &mut rng);
    let mut sums = Vec::new();
    orders.sort();
    sums.push(checksum(&orders));
    orders.sort_by_key(|order| order.cents);
    sums.push(checksum(&orders));
    orders.sort_by_cached_key(|order| (order.customer.clone(), Reverse(order.cents)));
    sums.push(checksum(&orders));
    // Large orders first, then whoever ordered first.
    orders.sort_by(|a, b| {
        (b.cents / 1000)
            .cmp(&(a.cents / 1000))
            .then(a.id.cmp(&b.id))
    });
    sums.push(checksum(&orders));
    println!(
        "order_sort count={count} sums={sums:?} first={} cents={}",
        orders[0].customer, orders[0].cents
    );
}

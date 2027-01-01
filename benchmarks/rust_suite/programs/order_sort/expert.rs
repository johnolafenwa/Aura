//! Sorts orders four ways by sorting small numbers in their place: customers become their
//! rank, and each order one packed key.
struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

#[derive(Clone, Copy)]
struct Order {
    priority: u64,
    customer: u32,
    rank: u64,
    cents: u64,
    id: u64,
}

fn checksum(orders: impl Iterator<Item = u64>) -> u64 {
    orders.fold(0, |sum, id| (sum * 31 + id) % 1000000007)
}

fn main() {
    let count: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 173 };
    let customers = count / 10 + 1;
    let names: Vec<String> = (0..customers).map(|id| format!("customer-{id}")).collect();
    let mut sorted: Vec<usize> = (0..names.len()).collect();
    sorted.sort_unstable_by(|&a, &b| names[a].cmp(&names[b]));
    let mut ranks = vec![0; names.len()];
    for (rank, &customer) in sorted.iter().enumerate() {
        ranks[customer] = rank as u64;
    }
    let mut orders = Vec::with_capacity(count as usize);
    for id in 0..count as u64 {
        let priority = (rng.next() % 5) as u64;
        let customer = (rng.next() % customers) as u32;
        let cents = (rng.next() % 1000000) as u64;
        orders.push(Order {
            priority,
            customer,
            rank: ranks[customer as usize],
            cents,
            id,
        });
    }
    let mut sums = Vec::new();
    // The order's number fills the low bits, so an unstable sort keeps the right order.
    let mut keys: Vec<(u64, u64)> = Vec::with_capacity(orders.len());
    keys.extend(
        orders
            .iter()
            .map(|o| (o.priority << 32 | o.rank, o.cents << 40 | o.id)),
    );
    keys.sort_unstable();
    sums.push(checksum(keys.iter().map(|key| key.1 & 0xff_ffff_ffff)));
    // Equal amounts keep the place they had in the first order.
    let mut places: Vec<(u64, u64)> = Vec::with_capacity(orders.len());
    places.extend(
        keys.iter()
            .enumerate()
            .map(|(place, key)| ((key.1 >> 40) << 40 | place as u64, key.1 & 0xff_ffff_ffff)),
    );
    places.sort_unstable();
    sums.push(checksum(places.iter().map(|place| place.1)));
    let mut last: Vec<(u64, u64)> = places
        .iter()
        .map(|&(key, id)| {
            let order = &orders[id as usize];
            (
                order.rank << 20 | (1_000_000 - order.cents),
                key << 24 >> 24 << 24 | id,
            )
        })
        .collect();
    last.sort_unstable();
    sums.push(checksum(last.iter().map(|key| key.1 & 0xff_ffff)));
    let mut sizes: Vec<u64> = orders
        .iter()
        .map(|order| (999 - order.cents / 1000) << 40 | order.id)
        .collect();
    sizes.sort_unstable();
    sums.push(checksum(sizes.iter().map(|key| key & 0xff_ffff_ffff)));
    let first = &orders[(sizes[0] & 0xff_ffff_ffff) as usize];
    println!(
        "order_sort count={count} sums={sums:?} first={} cents={}",
        names[first.customer as usize], first.cents
    );
}

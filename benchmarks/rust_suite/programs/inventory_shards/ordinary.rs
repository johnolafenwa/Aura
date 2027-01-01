//! One owner per shard. Each owns a fixed array of stock levels and
//! handles requests in the order the router sends them.
use tokio::sync::mpsc;
const SHARDS: usize = 8;
const BINS: usize = 128;

struct Order {
    sku: usize,
    units: u64,
    delivery: bool,
}

async fn warehouse(index: usize, mut orders: mpsc::Receiver<Order>) -> (u64, u64, u64, u64) {
    let mut stock = [15; BINS];
    let (mut sold, mut rejected) = (0, 0);
    while let Some(order) = orders.recv().await {
        let shelf = order.sku / SHARDS;
        if order.delivery {
            stock[shelf] += order.units
        } else if stock[shelf] >= order.units {
            stock[shelf] -= order.units;
            sold += order.units;
        } else {
            rejected += 1
        }
    }
    let audit = stock
        .iter()
        .enumerate()
        .map(|(i, &qty)| (i * SHARDS + index + 1) as u64 * qty)
        .sum();
    (sold, rejected, stock.iter().sum(), audit)
}

async fn run() {
    let events: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut lanes = Vec::new();
    let mut workers = Vec::new();
    for i in 0..SHARDS {
        let (tx, rx) = mpsc::channel(128);
        lanes.push(tx);
        workers.push(tokio::spawn(warehouse(i, rx)));
    }
    let mut state = 17u64;
    for _ in 0..events {
        state = (state * 48271 + 11) % 2147483647;
        let sku = state as usize % (SHARDS * BINS);
        state = (state * 48271 + 11) % 2147483647;
        let delivery = state % 5 == 0;
        let units = if delivery { 15 } else { state % 7 + 1 };
        lanes[sku % SHARDS]
            .send(Order {
                sku,
                units,
                delivery,
            })
            .await
            .unwrap();
    }
    drop(lanes);
    let (mut sold, mut rejected, mut stock, mut audit) = (0, 0, 0, 0);
    for owner in workers {
        let (sales, denied, remaining, checksum) = owner.await.unwrap();
        sold += sales;
        rejected += denied;
        stock += remaining;
        audit += checksum;
    }
    println!("inventory_shards events={events} sold={sold} rejected={rejected} stock={stock} audit={audit}");
}

#[tokio::main]
async fn main() {
    // A task of its own runs on a worker, which is quicker than running in `main`.
    tokio::spawn(run()).await.unwrap()
}

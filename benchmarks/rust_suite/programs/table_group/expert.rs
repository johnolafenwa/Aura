//! Filters a sales table and totals it by two columns, one thread per part of
//! the rows, with hashbrown and its fast default hash. Polars 0.55.2 took more
//! than three times as long on this query, so it is not the expert here.
use hashbrown::HashMap;
use std::cmp::Reverse;
use std::ops::Range;
use std::thread;

const PARTS: usize = 4;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Sales {
    region: Vec<i64>,
    product: Vec<i64>,
    quantity: Vec<i64>,
    price: Vec<i64>,
}

fn generate(rows: usize) -> Sales {
    let mut rng = Rng { state: 67 };
    let mut sales = Sales {
        region: Vec::new(),
        product: Vec::new(),
        quantity: Vec::new(),
        price: Vec::new(),
    };
    for _ in 0..rows {
        let r = rng.next();
        sales.region.push(r % 50);
        sales.product.push(r / 50 % 200);
        sales.quantity.push(r / 10000 % 20 + 1);
        sales.price.push(r / 200000 % 5000 + 100);
    }
    sales
}

#[derive(Clone, Copy, Default)]
struct Total {
    orders: i64,
    revenue: i64,
    largest: i64,
}

impl Total {
    fn add(&mut self, more: Total) {
        self.orders += more.orders;
        self.revenue += more.revenue;
        self.largest = self.largest.max(more.largest);
    }
}

type Totals = HashMap<(i64, i64), Total>;

fn group(sales: &Sales, rows: Range<usize>, minimum: i64) -> Totals {
    let mut totals = Totals::new();
    for row in rows {
        let quantity = sales.quantity[row];
        if quantity >= minimum {
            let revenue = quantity * sales.price[row];
            let key = (sales.region[row], sales.product[row]);
            totals.entry(key).or_default().add(Total {
                orders: 1,
                revenue,
                largest: revenue,
            });
        }
    }
    totals
}

fn main() {
    let rows: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let sales = generate(rows);
    let mut groups = 0;
    let mut checksum = 0;
    for minimum in [1, 3, 5, 10, 15, 18] {
        let mut totals = Totals::new();
        thread::scope(|scope| {
            let parts: Vec<_> = (0..PARTS)
                .map(|part| {
                    let range = rows * part / PARTS..rows * (part + 1) / PARTS;
                    let sales = &sales;
                    scope.spawn(move || group(sales, range, minimum))
                })
                .collect();
            for part in parts {
                for (key, total) in part.join().unwrap() {
                    totals.entry(key).or_default().add(total);
                }
            }
        });
        let mut order: Vec<_> = totals.into_iter().collect();
        order.sort_by_key(|(key, total)| (Reverse(total.revenue), *key));
        groups += order.len();
        for ((region, product), total) in order {
            checksum = (checksum * 31
                + total.revenue
                + region * 200
                + product
                + total.orders
                + total.largest)
                % 1000000007;
        }
    }
    println!("table_group rows={rows} groups={groups} checksum={checksum}");
}

//! Joins orders to products on a text key and totals the revenue of each
//! category, with hashbrown and its fast default hash. Polars 0.55.2 was a
//! little slower on this query, so it is not the expert here.
use hashbrown::HashMap;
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

struct Products {
    sku: Vec<String>,
    category: Vec<String>,
    price: Vec<i64>,
}

struct Orders {
    sku: Vec<String>,
    quantity: Vec<i64>,
}

fn make_products(rng: &mut Rng, count: i64) -> Products {
    let kinds = [
        "tools", "garden", "kitchen", "toys", "books", "music", "sport", "office",
    ];
    let mut products = Products {
        sku: Vec::new(),
        category: Vec::new(),
        price: Vec::new(),
    };
    for id in 0..count {
        let r = rng.next();
        products.sku.push(format!("SKU-{:07}", id * 7));
        products
            .category
            .push(format!("{}/{}", kinds[(r % 8) as usize], r / 8 % 40));
        products.price.push(r / 320 % 9000 + 100);
    }
    products
}

fn make_orders(rng: &mut Rng, count: i64, products: i64) -> Orders {
    let mut orders = Orders {
        sku: Vec::new(),
        quantity: Vec::new(),
    };
    for _ in 0..count {
        let r = rng.next();
        // About one order in ten names a product that is not in the table.
        orders
            .sku
            .push(format!("SKU-{:07}", r % (products + products / 10) * 7));
        orders.quantity.push(r / 1000 % 9 + 1);
    }
    orders
}

#[derive(Default)]
struct Total {
    orders: i64,
    revenue: i64,
}

fn main() {
    let count: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 73 };
    let products = make_products(&mut rng, count / 20 + 10);
    let orders = make_orders(&mut rng, count, products.sku.len() as i64);
    let row_of: HashMap<&str, usize> = products
        .sku
        .iter()
        .enumerate()
        .map(|(row, sku)| (sku.as_str(), row))
        .collect();
    let mut totals: HashMap<&str, Total> = HashMap::new();
    let mut matched = 0;
    for (sku, quantity) in orders.sku.iter().zip(&orders.quantity) {
        if let Some(&row) = row_of.get(sku.as_str()) {
            matched += 1;
            let total = totals.entry(&products.category[row]).or_default();
            total.orders += 1;
            total.revenue += products.price[row] * quantity;
        }
    }
    let mut ranked: Vec<_> = totals.into_iter().collect();
    ranked.sort_by_key(|(category, total)| (Reverse(total.revenue), *category));
    let mut checksum = 0;
    for (category, total) in &ranked {
        checksum =
            (checksum * 31 + total.revenue + total.orders + category.len() as i64) % 1000000007;
    }
    println!(
        "table_join orders={count} matched={matched} categories={} best={} revenue={} checksum={checksum}",
        ranked.len(),
        ranked[0].0,
        ranked[0].1.revenue
    );
}

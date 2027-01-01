//! Groups sales by region and then by product, and finds the middle price of each group.
use std::collections::HashMap;

const REGIONS: [&str; 8] = [
    "north", "south", "east", "west", "centre", "coast", "islands", "abroad",
];

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Sale {
    region: String,
    product: String,
    price: i64,
}

fn make_sales(count: i64, products: i64, rng: &mut Rng) -> Vec<Sale> {
    (0..count)
        .map(|_| Sale {
            region: REGIONS[(rng.next() % 8) as usize].to_string(),
            product: format!("product {}", rng.next() % products),
            price: 100 + rng.next() % 100000,
        })
        .collect()
}

fn group_sales(sales: &[Sale]) -> HashMap<String, HashMap<String, Vec<i64>>> {
    let mut groups: HashMap<String, HashMap<String, Vec<i64>>> = HashMap::new();
    for sale in sales {
        groups
            .entry(sale.region.clone())
            .or_default()
            .entry(sale.product.clone())
            .or_default()
            .push(sale.price);
    }
    groups
}

fn middle(prices: &[i64]) -> i64 {
    let mut ordered = prices.to_vec();
    ordered.sort();
    let half = ordered.len() / 2;
    if ordered.len() % 2 == 1 {
        return ordered[half];
    }
    (ordered[half - 1] + ordered[half]) / 2
}

fn main() {
    let count: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 197 };
    let sales = make_sales(count, count / 200 + 1, &mut rng);
    let groups = group_sales(&sales);
    let mut number = 0;
    let mut middles = 0;
    let mut best = 0;
    let mut best_name = String::new();
    let mut regions: Vec<&String> = groups.keys().collect();
    regions.sort();
    for region in regions {
        let mut products: Vec<&String> = groups[region].keys().collect();
        products.sort();
        for product in products {
            let prices = &groups[region][product];
            number += 1;
            middles += middle(prices);
            let total: i64 = prices.iter().sum();
            if total > best {
                best = total;
                best_name = format!("{region}/{product}");
            }
        }
    }
    println!(
        "sales_groups count={count} groups={number} middles={middles} best={best_name}:{best}"
    );
}

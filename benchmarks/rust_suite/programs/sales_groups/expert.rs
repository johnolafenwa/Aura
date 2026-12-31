//! Groups sales by turning each region and product into a number and counting the sales of
//! each group first, so that all prices fit in one list.
use hashbrown::HashMap;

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
    region: &'static str,
    product: String,
    price: u32,
}

fn main() {
    let count: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 197 };
    let products = count / 200 + 1;
    let sales: Vec<Sale> = (0..count)
        .map(|_| {
            let region = REGIONS[(rng.next() % 8) as usize];
            let mut product = String::with_capacity(16);
            product.push_str("product ");
            product.push_str(itoa::Buffer::new().format(rng.next() % products));
            Sale {
                region,
                product,
                price: (100 + rng.next() % 100000) as u32,
            }
        })
        .collect();

    let mut groups: HashMap<(&str, &str), u32> = HashMap::with_capacity(products as usize * 8);
    let mut sizes: Vec<u32> = Vec::with_capacity(products as usize * 8);
    let of_sale: Vec<u32> = sales
        .iter()
        .map(|sale| {
            let next = groups.len() as u32;
            let group = *groups.entry((&sale.product, sale.region)).or_insert(next);
            if group == next {
                sizes.push(0);
            }
            sizes[group as usize] += 1;
            group
        })
        .collect();
    let mut starts = vec![0u32; sizes.len()];
    for group in 1..sizes.len() {
        starts[group] = starts[group - 1] + sizes[group - 1];
    }
    let mut prices = vec![0u32; sales.len()];
    let mut next = starts.clone();
    for (sale, &group) in sales.iter().zip(&of_sale) {
        prices[next[group as usize] as usize] = sale.price;
        next[group as usize] += 1;
    }
    let mut middles = 0;
    let mut best = (0, std::cmp::Reverse(("", "")));
    for (&(product, region), &group) in &groups {
        let start = starts[group as usize] as usize;
        let prices = &mut prices[start..start + sizes[group as usize] as usize];
        let total: u64 = prices.iter().map(|&price| price as u64).sum();
        best = best.max((total, std::cmp::Reverse((region, product))));
        let (length, half) = (prices.len(), prices.len() / 2);
        let (below, &mut middle, _) = prices.select_nth_unstable(half);
        middles += if length % 2 == 1 {
            middle as u64
        } else {
            (*below.iter().max().unwrap() as u64 + middle as u64) / 2
        };
    }
    let (total, std::cmp::Reverse((region, product))) = best;
    println!(
        "sales_groups count={count} groups={} middles={middles} best={region}/{product}:{total}",
        groups.len()
    );
}

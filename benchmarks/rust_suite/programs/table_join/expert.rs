//! Joins orders to products on a text key and totals the revenue of each
//! category with Polars and its streaming engine.
use polars::prelude::*;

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

fn main() -> PolarsResult<()> {
    let count: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 73 };
    let products = make_products(&mut rng, count / 20 + 10);
    let orders = make_orders(&mut rng, count, products.sku.len() as i64);
    let products = DataFrame::new(
        products.sku.len(),
        vec![
            Column::new("sku".into(), products.sku),
            Column::new("category".into(), products.category),
            Column::new("price".into(), products.price),
        ],
    )?;
    let orders = DataFrame::new(
        orders.sku.len(),
        vec![
            Column::new("sku".into(), orders.sku),
            Column::new("quantity".into(), orders.quantity),
        ],
    )?;
    let ranked = orders
        .lazy()
        .inner_join(products.lazy(), col("sku"), col("sku"))
        .group_by([col("category")])
        .agg([
            len().cast(DataType::Int64).alias("orders"),
            (col("price") * col("quantity")).sum().alias("revenue"),
        ])
        .sort_by_exprs(
            [col("revenue"), col("category")],
            SortMultipleOptions::default().with_order_descending_multi([true, false]),
        )
        .collect_with_engine(Engine::Streaming)?
        .unwrap_single();
    let categories = ranked.column("category")?.str()?;
    let revenues = ranked.column("revenue")?.i64()?;
    let counts = ranked.column("orders")?.i64()?;
    let mut matched = 0;
    let mut checksum = 0;
    for row in 0..ranked.height() {
        let category = categories.get(row).unwrap();
        let orders = counts.get(row).unwrap();
        matched += orders;
        checksum = (checksum * 31 + revenues.get(row).unwrap() + orders + category.len() as i64)
            % 1000000007;
    }
    println!(
        "table_join orders={count} matched={matched} categories={} best={} revenue={} checksum={checksum}",
        ranked.height(),
        categories.get(0).unwrap(),
        revenues.get(0).unwrap()
    );
    Ok(())
}

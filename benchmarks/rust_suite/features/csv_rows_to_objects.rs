//! Reads CSV text into objects and groups them.
use std::collections::HashMap;

struct Sale {
    city: String,
    units: i64,
    price: f64,
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let lines: Vec<String> = (0..n)
        .map(|i| format!("city{},{},{}", i % 20, i % 7, (i % 100) as f64 / 4.0))
        .collect();
    let text = lines.join("\n");
    let mut sales = Vec::new();
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .from_reader(text.as_bytes());
    let rows: Vec<Vec<String>> = reader
        .records()
        .map(|row| row.unwrap().iter().map(String::from).collect())
        .collect();
    for row in &rows {
        sales.push(Sale {
            city: row[0].clone(),
            units: row[1].parse().unwrap_or(0),
            price: row[2].parse().unwrap_or(0.0),
        });
    }
    let mut by_city: HashMap<String, f64> = HashMap::new();
    for sale in &sales {
        *by_city.entry(sale.city.clone()).or_insert(0.0) += sale.units as f64 * sale.price;
    }
    println!(
        "csv_rows_to_objects n={n} rows={} cities={} first={:.2}",
        sales.len(),
        by_city.len(),
        by_city["city0"]
    );
}

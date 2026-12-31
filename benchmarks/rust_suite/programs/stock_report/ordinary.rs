//! Writes a stock report as fixed-width text: aligned names, prices, percentages and totals.
const ITEMS: [&str; 8] = [
    "bolt",
    "hex nut",
    "washer",
    "wood screw",
    "hinge",
    "bracket",
    "drawer slide",
    "wall anchor",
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

struct Row {
    code: String,
    name: String,
    count: i64,
    price: f64,
    change: f64,
}

fn make_rows(count: usize, rng: &mut Rng) -> Vec<Row> {
    (0..count)
        .map(|i| Row {
            code: format!("{:03}-{:05}", rng.next() % 1000, i % 100000),
            name: ITEMS[(rng.next() % 8) as usize].to_string(),
            count: rng.next() % 5000,
            price: (rng.next() % 100000) as f64 / 100.0,
            change: (rng.next() % 2001 - 1000) as f64 / 1000.0,
        })
        .collect()
}

fn format_page(rows: &[Row], page: usize) -> String {
    let mut lines = vec![format!(
        "{:<10} {:<14}|{:>7} {:>10} {:>8} {:>14}",
        "Code", "Item", "Count", "Price", "Change", "Value"
    )];
    lines.push("-".repeat(66));
    let mut total = 0.0;
    for row in rows {
        let value = row.count as f64 * row.price;
        total += value;
        let flag = if row.count < 100 { " low" } else { "" };
        let change = format!("{:+.1}%", row.change * 100.0);
        lines.push(format!(
            "{:<10} {:<14}|{:>7} {:>10.2} {change:>8} {value:>14.2}{flag}",
            row.code, row.name, row.count, row.price
        ));
    }
    lines.push(format!("{:^66}", format!("page {page}")));
    lines.push(format!("{:<25}|{total:>40.2}", "Total"));
    lines.join("\n")
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 151 };
    let rows = make_rows(count, &mut rng);
    let mut bytes = 0;
    let mut checksum = 0;
    let mut last = String::new();
    for (page, rows) in rows.chunks(50).enumerate() {
        let text = format_page(rows, page + 1);
        bytes += text.len();
        for byte in text.bytes() {
            checksum = (checksum * 31 + byte as u64) % 1000000007;
        }
        last = text[text.len() - 14..].to_string();
    }
    println!(
        "stock_report rows={count} bytes={bytes} checksum={checksum} last={}",
        last.trim()
    );
}

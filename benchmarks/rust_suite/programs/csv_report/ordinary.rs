//! Totals a CSV export with quoted fields, using the csv crate the usual way.
use std::collections::HashMap;
use std::fmt::Write;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn generate(rows: i64) -> String {
    let mut rng = Rng { state: 17 };
    let mut text = String::from("id,customer,note,amount\n");
    for id in 0..rows {
        let r = rng.next();
        let customer = r % 5000;
        let amount = r / 5000 % 100000;
        match r % 4 {
            0 => writeln!(
                text,
                "{id},\"Shop, {customer}\",\"said \"\"ok\"\"\",{amount}"
            ),
            1 => writeln!(text, "{id},\"Shop, {customer}\",\"two\nlines\",{amount}"),
            _ => writeln!(text, "{id},\"Shop, {customer}\",plain note,{amount}"),
        }
        .unwrap();
    }
    text
}

fn main() {
    let rows: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let text = generate(rows);
    let mut totals: HashMap<String, i64> = HashMap::new();
    let mut note_bytes = 0;
    let mut reader = csv::Reader::from_reader(text.as_bytes());
    for record in reader.records() {
        let record = record.unwrap();
        note_bytes += record[2].len();
        let amount: i64 = record[3].parse().unwrap();
        *totals.entry(record[1].to_string()).or_insert(0) += amount;
    }
    let total: i64 = totals.values().sum();
    let best = totals.values().max().unwrap();
    println!(
        "csv_report rows={rows} bytes={} customers={} notes={note_bytes} total={total} best={best}",
        text.len(),
        totals.len()
    );
}

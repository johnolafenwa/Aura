//! Totals a CSV export with quoted fields, reusing one byte record as the csv
//! crate's performance guide advises, with a faster hash.
use hashbrown::HashMap;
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
    let mut totals: HashMap<Vec<u8>, i64> = HashMap::new();
    let mut note_bytes = 0;
    let mut reader = csv::Reader::from_reader(text.as_bytes());
    let mut record = csv::ByteRecord::new();
    while reader.read_byte_record(&mut record).unwrap() {
        note_bytes += record[2].len();
        let amount = record[3]
            .iter()
            .fold(0, |value, byte| value * 10 + i64::from(byte - b'0'));
        match totals.get_mut(&record[1]) {
            Some(total) => *total += amount,
            None => {
                totals.insert(record[1].to_vec(), amount);
            }
        }
    }
    let total: i64 = totals.values().sum();
    let best = totals.values().max().unwrap();
    println!(
        "csv_report rows={rows} bytes={} customers={} notes={note_bytes} total={total} best={best}",
        text.len(),
        totals.len()
    );
}

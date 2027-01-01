//! The benchmark: makes the CSV files, runs a script over them and sums up
//! what it printed and wrote.

use std::fmt::Write;
use std::fs;
use std::io;
use std::path::Path;

use crate::bytes::Crc32;
use crate::date;
use crate::session::Session;
use crate::value::{Text, Type, Value};

const COUNTRIES: [&str; 10] = ["FR", "DE", "NG", "JP", "PE", "NO", "EG", "EC", "AU", "CA"];
const SEGMENTS: [&str; 3] = ["retail", "wholesale", "online"];
const PRODUCTS: [&str; 10] = [
    "lamp",
    "desk",
    "chair",
    "shelf",
    "clock",
    "mirror",
    "carpet",
    "stool",
    "\"table, round\"",
    "\"sofa \"\"XL\"\"\"",
];
const WORDS: [&str; 8] = [
    "fast", "late", "gift", "bulk", "fragile", "return", "repeat", "urgent",
];

const SCRIPT: &str = r#"
read "customers.csv" (id int required, country str required, segment str, joined date, credit dec) as customers;
read "events.csv" (id int required, day date required, customer int required, product str, quantity int required, price dec required, discount dec, express bool, note str) as raw;
write raw to "events.acol";
write customers to "customers.acol" group 5000;
open "events.acol" as events;
stats events;
show from events | where day >= @2023-06-01 and day < @2023-07-01 | derive net = quantity * price - coalesce(discount, 0.00) | group product agg orders = count(), units = sum(quantity), revenue = sum(net) | sort revenue desc;
show from events | join customers on customer == id | group country, segment agg orders = count(), buyers = distinct(customer), average = avg(quantity * price) | sort country, segment;
let monthly = from events | derive month = month_start(day), amount = quantity * price | group month, product agg revenue = sum(amount), best = max(amount) | window by product order month derive previous = lag(revenue, 1), so_far = running_sum(revenue) | derive growth = float(revenue) / float(previous) - 1.0;
show from monthly | where growth > 0.05 | sort growth desc, month, product | limit 20;
save from monthly | sort month, product to "monthly.csv";
show from events | where contains(note, "urgent") and express and price between 100.00 and 200.00 | select id, day, upper(product) as product, price | sort price desc, id | limit 15;
show from events | where discount is null | agg rows = count(), units = sum(quantity), first_day = min(day), last_day = max(day);
show from customers | join anti events on id == customer | group country agg idle = count() | sort idle desc, country;
let big = from events | derive amount = quantity * price | group customer agg spent = sum(amount), last = max(day) | sort spent desc, customer | limit 1000;
show from big | join customers on customer == id | where spent > coalesce(credit, 500.00) | window by country order spent desc derive place = rank() | where place <= 2 | select country, place, customer, spent, last, credit | sort country, place, customer;
show from events | derive tag = substr(note, 0, 6), weekend = weekday(day) >= 5 | group tag, weekend agg n = count(), mean = avg(price) | sort n desc, tag, weekend | limit 12;
show from events | where id in (1, 77, 500, 1999, 123456) or note == "gift gift 7" | distinct product | select product, id, text(day) + "/" + note as label;
show from events | where day == @2024-02-29 | derive size = if(quantity >= 7, "large", if(quantity >= 4, "medium", "small")) | group size agg n = count(), least_price = min(price), spread = greatest(dec(1), max(price)) | sort size;
save from events | sort note, id | limit 5000 to "sorted.csv";
counters;
"#;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0 * 48_271 % 2_147_483_647;
        self.0
    }
}

fn pick<'a>(items: &[&'a str], number: u64) -> &'a str {
    items[number as usize % items.len()]
}

fn date_text(first: i64, days: u64) -> String {
    Text(Type::Date, &Value::Int(first + days as i64)).to_string()
}

fn customers_csv(customers: u64, rng: &mut Rng) -> String {
    let first_day = date::from_civil(2015, 1, 1);
    let mut csv = String::from("id,country,segment,joined,limit\n");
    for id in 1..=customers {
        let r = rng.next();
        let country = pick(&COUNTRIES, r);
        let segment = pick(&SEGMENTS, r / 10);
        let joined = date_text(first_day, r / 30 % 3000);
        let _ = write!(csv, "{id},{country},{segment},{joined},");
        if r % 11 != 0 {
            let _ = write!(csv, "{}.{}", r / 90 % 9000 + 100, r % 90 + 10);
        }
        csv.push('\n');
    }
    csv
}

fn events_csv(rows: u64, customers: u64, rng: &mut Rng) -> String {
    let first_day = date::from_civil(2023, 1, 1);
    let mut csv = String::from("id,day,customer,product,quantity,price,discount,express,note\n");
    for id in 1..=rows {
        let r = rng.next();
        let s = rng.next();
        let day = date_text(first_day, id * 730 / (rows + 1));
        let customer = r % customers + 1;
        let product = pick(&PRODUCTS, r / 1000);
        let _ = write!(csv, "{id},{day},{customer},{product},");
        if id % 499 == 0 {
            csv.push_str("many");
        } else {
            let _ = write!(csv, "{}", s % 9 + 1);
        }
        let _ = write!(csv, ",{}.{},", s / 9 % 400 + 5, s / 4000 % 90 + 10);
        if s % 3 == 0 {
            let _ = write!(csv, "{}.{}0", s / 7 % 20, s / 31 % 10);
        }
        let express = r % 5 == 0;
        let (first, second) = (pick(&WORDS, s / 11), pick(&WORDS, r / 13));
        let _ = writeln!(csv, ",{express},{first} {second} {}", r / 17 % 1000);
    }
    csv
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(14_695_981_039_346_656_037, |hash, &byte| {
            (hash ^ u64::from(byte)).wrapping_mul(1_099_511_628_211)
        })
}

/// Runs the benchmark in `dir` and gives its result line.
pub fn run(rows: u64, dir: &Path) -> io::Result<String> {
    let mut rng = Rng(41);
    let customers = rows / 50 + 10;
    fs::write(
        dir.join("customers.csv"),
        customers_csv(customers, &mut rng),
    )?;
    fs::write(
        dir.join("events.csv"),
        events_csv(rows, customers, &mut rng),
    )?;

    let mut session = Session::new(dir);
    let output = session.run_script(SCRIPT);

    let mut stored = 0;
    let mut files = Crc32::new();
    for name in ["events.acol", "customers.acol", "monthly.csv", "sorted.csv"] {
        let bytes = fs::read(dir.join(name))?;
        if name == "events.acol" {
            stored = bytes.len();
        }
        files.update(&bytes);
    }
    Ok(format!(
        "columnar_pipeline rows={rows} rejected={} stored={stored} files={} checksum={}",
        session.last_rejected,
        files.finish(),
        fnv1a(output.as_bytes())
    ))
}

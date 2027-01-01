//! The benchmark: makes the CSV files, runs a script over them and sums up
//! what it printed and wrote.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

use crate::date;
use crate::format::{date_text, push_uint};
use crate::session::Session;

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
    #[inline(always)]
    fn next(&mut self) -> u64 {
        // The modulus is 2^31 - 1, so the high bits can be added to the low.
        let product = self.0 * 48_271;
        let sum = (product & 0x7fff_ffff) + (product >> 31);
        self.0 = if sum >= 0x7fff_ffff {
            sum - 0x7fff_ffff
        } else {
            sum
        };
        self.0
    }
}

/// Texts of at most 16 bytes, which can all be copied in one way.
struct Items<const N: usize>([([u8; 16], usize); N]);

impl<const N: usize> Items<N> {
    fn new(items: [&str; N]) -> Self {
        Items(items.map(|item| {
            let mut bytes = [0; 16];
            bytes[..item.len()].copy_from_slice(item.as_bytes());
            (bytes, item.len())
        }))
    }

    #[inline(always)]
    fn push(&self, out: &mut Vec<u8>, number: u64) {
        let (bytes, length) = &self.0[number as usize % N];
        out.extend_from_slice(bytes);
        out.truncate(out.len() - 16 + length);
    }
}

/// A file that is written in pieces that stay in the cache.
struct CsvFile {
    file: File,
    buffer: Vec<u8>,
}

const PIECE: usize = 1 << 17;

impl CsvFile {
    fn create(path: &Path) -> io::Result<Self> {
        Ok(CsvFile {
            file: File::create(path)?,
            buffer: Vec::with_capacity(PIECE + 1_024),
        })
    }

    /// Writes the buffer when it is full, or anyway at the end.
    #[inline(always)]
    fn flush(&mut self, at_end: bool) -> io::Result<()> {
        if self.buffer.len() >= PIECE || at_end {
            self.file.write_all(&self.buffer)?;
            self.buffer.clear();
        }
        Ok(())
    }
}

fn write_customers(path: &Path, customers: u64, rng: &mut Rng) -> io::Result<()> {
    let first_day = date::from_civil(2015, 1, 1);
    let (countries, segments) = (Items::new(COUNTRIES), Items::new(SEGMENTS));
    let mut out = CsvFile::create(path)?;
    out.buffer
        .extend_from_slice(b"id,country,segment,joined,limit\n");
    for id in 1..=customers {
        let csv = &mut out.buffer;
        let r = rng.next();
        push_uint(csv, id);
        csv.push(b',');
        countries.push(csv, r);
        csv.push(b',');
        segments.push(csv, r / 10);
        csv.push(b',');
        csv.extend_from_slice(&date_text(first_day + (r / 30 % 3000) as i64));
        csv.push(b',');
        if r % 11 != 0 {
            push_uint(csv, r / 90 % 9000 + 100);
            csv.push(b'.');
            push_uint(csv, r % 90 + 10);
        }
        csv.push(b'\n');
        out.flush(false)?;
    }
    out.flush(true)
}

fn write_events(path: &Path, rows: u64, customers: u64, rng: &mut Rng) -> io::Result<()> {
    let first_day = date::from_civil(2023, 1, 1);
    let (products, words) = (Items::new(PRODUCTS), Items::new(WORDS));
    let booleans = Items::new([",false,", ",true,"]);
    let mut out = CsvFile::create(path)?;
    out.buffer
        .extend_from_slice(b"id,day,customer,product,quantity,price,discount,express,note\n");
    let mut days = 0;
    let mut day = date_text(first_day);
    for id in 1..=rows {
        let csv = &mut out.buffer;
        let r = rng.next();
        let s = rng.next();
        // The days grow with the ids, so most rows repeat the day before.
        while (days + 1) * (rows + 1) <= id * 730 {
            days += 1;
            day = date_text(first_day + days as i64);
        }
        push_uint(csv, id);
        csv.push(b',');
        csv.extend_from_slice(&day);
        csv.push(b',');
        push_uint(csv, r % customers + 1);
        csv.push(b',');
        products.push(csv, r / 1000);
        csv.push(b',');
        if id % 499 == 0 {
            csv.extend_from_slice(b"many");
        } else {
            push_uint(csv, s % 9 + 1);
        }
        csv.push(b',');
        push_uint(csv, s / 9 % 400 + 5);
        csv.push(b'.');
        push_uint(csv, s / 4000 % 90 + 10);
        csv.push(b',');
        if s % 3 == 0 {
            push_uint(csv, s / 7 % 20);
            csv.extend_from_slice(&[b'.', b'0' + (s / 31 % 10) as u8, b'0']);
        }
        booleans.push(csv, u64::from(r % 5 == 0));
        words.push(csv, s / 11);
        csv.push(b' ');
        words.push(csv, r / 13);
        csv.push(b' ');
        push_uint(csv, r / 17 % 1000);
        csv.push(b'\n');
        out.flush(false)?;
    }
    out.flush(true)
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
    write_customers(&dir.join("customers.csv"), customers, &mut rng)?;
    write_events(&dir.join("events.csv"), rows, customers, &mut rng)?;

    let mut session = Session::new(dir);
    let output = session.run_script(SCRIPT);

    let mut stored = 0;
    let mut files = crc32fast::Hasher::new();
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
        files.finalize(),
        fnv1a(&output)
    ))
}

//! Writes the files of two months of a shop, and runs a whole life of a store on them.

use crate::calendar;
use crate::colfile::ColumnFile;
use crate::session::Session;
use crate::store;
use crate::value::{self, Type};
use std::fs;
use std::io;
use std::path::Path;

const FIRST_DEFINITIONS: &str = include_str!("first.features");
const SECOND_DEFINITIONS: &str = include_str!("second.features");
const BATCHES: usize = 8;
/// 2024-01-01T00:00:00
const START: i64 = 1_704_067_200;
const SPAN: i64 = 5_184_000;
const CHANNELS: [&str; 8] = [
    "web", "app", "web", "store", "app", "web", "partner", "test",
];
const COUPONS: [&str; 4] = ["SAVE5", "\"SPRING, 20%\"", "FRIEND", "\"BUY \"\"2\"\"\""];
const DEVICES: [&str; 3] = ["phone", "laptop", "tablet"];

const LAST_COMMANDS: &str = r#"
backfill user_spend@1 from @2024-01-15
backfill user_activity from @2024-02-01
compact item_stats
training checkout "labels.csv" to "training"
drift checkout "training"
checkpoint
materialize user_activity
serve checkout "requests-7.csv" to "answers-7.csv" batch 200
cut "store/journal" 5
reopen
serve checkout "requests-7.csv" to "answers-7.csv" batch 200
show user_spend 3
online item_stats "item-0002"
lineage orders.amount
lineage user_activity.busy
check
list
"#;

struct Random(i64);

impl Random {
    fn next(&mut self) -> i64 {
        // 2^31 is 1 more than the divisor, so the high bits count as they are.
        let product = self.0 * 48_271;
        let sum = (product & 0x7FFF_FFFF) + (product >> 31);
        self.0 = if sum >= 2_147_483_647 {
            sum - 2_147_483_647
        } else {
            sum
        };
        self.0
    }
}

struct Generator<'a> {
    directory: &'a Path,
    random: Random,
    size: i64,
    users: i64,
    items: i64,
}

fn write_int(out: &mut Vec<u8>, number: i64) {
    value::write_number(out, number, Type::Int);
}

/// Writes a number with zeros in front when it has fewer than `digits` digits.
fn write_padded(out: &mut Vec<u8>, number: i64, digits: u32) {
    let mut limit = 10i64.pow(digits - 1);
    while number < limit && limit > 1 {
        out.push(b'0');
        limit /= 10;
    }
    write_int(out, number);
}

fn write_item(out: &mut Vec<u8>, number: i64) {
    out.extend_from_slice(b"item-");
    write_padded(out, number, 4);
}

/// The batch of row `number` of `count`, counted from 1.
fn batch_of(number: i64, count: i64) -> usize {
    ((number - 1) * BATCHES as i64 / count) as usize
}

impl Generator<'_> {
    fn write(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        fs::write(self.directory.join(name), bytes)
    }

    /// Writes the batches `<name>-<b>.csv`, with a row for each number from 1 to `count`.
    fn write_batches(
        &mut self,
        name: &str,
        header: &str,
        count: i64,
        write_row: impl Fn(&Self, &mut Vec<u8>, i64, i64, i64),
    ) -> io::Result<()> {
        let mut number = 1;
        let mut out = Vec::new();
        for batch in 0..BATCHES {
            out.clear();
            out.extend_from_slice(header.as_bytes());
            out.push(b'\n');
            while number <= count && batch_of(number, count) == batch {
                let (r, s) = (self.random.next(), self.random.next());
                write_row(self, &mut out, number, r, s);
                number += 1;
            }
            self.write(&format!("{name}-{batch}.csv"), &out)?;
        }
        Ok(())
    }

    fn user(&self, r: i64, s: i64) -> i64 {
        (r % self.users) * (s / 3 % self.users) / self.users + 1
    }

    fn write_user_and_item(&self, out: &mut Vec<u8>, r: i64, s: i64) {
        write_int(out, self.user(r, s));
        out.push(b',');
        write_item(
            out,
            (s / 11 % self.items) * (r / 5 % self.items) / self.items,
        );
        out.push(b',');
    }

    /// The time of an event. Most come in their order, and one in `late_share` much too late.
    fn event_time(number: i64, count: i64, r: i64, s: i64, late_share: i64) -> i64 {
        let time = START + number * SPAN / (count + 1) - r / 7 % 1800;
        if s % late_share == 0 {
            time - s / 50 % 259_200
        } else {
            time
        }
    }

    fn write_order(&self, out: &mut Vec<u8>, i: i64, r: i64, s: i64) {
        write_int(out, if i % 97 == 0 { i - 1 } else { i });
        out.push(b',');
        self.write_user_and_item(out, r, s);
        if i % 499 == 0 {
            out.extend_from_slice(b"n/a");
        } else {
            write_int(out, s / 13 % 300 + 1);
            out.push(b'.');
            out.extend_from_slice(&value::pair((r / 17 % 100) as usize));
        }
        out.push(b',');
        write_int(out, r / 19 % 5 + 1);
        out.push(b',');
        out.extend_from_slice(CHANNELS[(s / 23 % 8) as usize].as_bytes());
        out.push(b',');
        if s % 4 == 0 {
            out.extend_from_slice(COUPONS[(s / 29 % 4) as usize].as_bytes());
        }
        out.push(b',');
        let orders = (self.size + 1) / 2;
        calendar::write_time(out, Self::event_time(i, orders, r, s, 50));
        out.push(b'\n');
    }

    fn write_visit(&self, out: &mut Vec<u8>, i: i64, r: i64, s: i64) {
        out.push(b'v');
        write_padded(out, if i % 89 == 0 { i - 1 } else { i }, 8);
        out.push(b',');
        self.write_user_and_item(out, r, s);
        if s % 9 != 0 {
            write_int(out, r / 19 % 600);
        }
        out.push(b',');
        out.extend_from_slice(DEVICES[(s / 23 % 3) as usize].as_bytes());
        out.push(b',');
        value::write_number(out, i64::from(r % 3 == 0), Type::Bool);
        out.push(b',');
        calendar::write_time(out, Self::event_time(i, self.size / 2, r, s, 40));
        out.push(b'\n');
    }

    fn write_requests(&mut self) -> io::Result<()> {
        for batch in 0..BATCHES {
            let mut out = b"user,item,time\n".to_vec();
            let start = START + (batch as i64 + 1) * SPAN / 8;
            for k in 0..=self.size / 40 {
                let (r, s) = (self.random.next(), self.random.next());
                write_int(&mut out, r % (self.users + self.users / 20 + 1) + 1);
                out.push(b',');
                write_item(&mut out, s % self.items);
                out.push(b',');
                calendar::write_time(&mut out, start + k);
                out.push(b'\n');
            }
            self.write(&format!("requests-{batch}.csv"), &out)?;
        }
        Ok(())
    }

    fn write_labels(&mut self) -> io::Result<()> {
        let mut out = b"request,user,item,time,label\n".to_vec();
        for k in 1..=self.size / 10 + 1 {
            let (r, s) = (self.random.next(), self.random.next());
            write_int(&mut out, k);
            out.push(b',');
            write_int(&mut out, self.user(r, s));
            out.push(b',');
            write_item(&mut out, r / 5 % self.items);
            out.push(b',');
            calendar::write_time(&mut out, START + s % SPAN);
            out.push(b',');
            write_int(&mut out, r / 7 % 2);
            out.push(b'\n');
        }
        self.write("labels.csv", &out)
    }

    fn write_all(&mut self) -> io::Result<()> {
        self.write_batches(
            "orders",
            "order_id,user_id,item,amount,quantity,channel,coupon,at",
            (self.size + 1) / 2,
            Self::write_order,
        )?;
        self.write_batches(
            "visits",
            "visit,user_id,item,seconds,device,clicked,at",
            self.size / 2,
            Self::write_visit,
        )?;
        self.write_requests()?;
        self.write_labels()?;
        self.write("first.features", FIRST_DEFINITIONS.as_bytes())?;
        self.write("second.features", SECOND_DEFINITIONS.as_bytes())
    }
}

/// The commands for one batch of events.
fn batch_commands(batch: usize) -> String {
    let change = match batch {
        4 => "apply \"second.features\"\n",
        _ => "",
    };
    format!(
        r#"ingest orders "orders-{batch}.csv"
ingest visits "visits-{batch}.csv"
{change}compute user_spend to closed
compute user_activity to closed
compute item_stats to closed
materialize user_spend
materialize user_activity
materialize item_stats
serve checkout "requests-{batch}.csv" to "answers-{batch}.csv" batch 200
"#
    )
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(14_695_981_039_346_656_037, |hash, &byte| {
            (hash ^ u64::from(byte)).wrapping_mul(1_099_511_628_211)
        })
}

/// The CRC-32 of all files that the benchmark made.
fn files_crc(directory: &Path) -> Result<u32, String> {
    let root = directory.join("store");
    let mut files = Vec::new();
    store::list_files(&root, "", &mut files).map_err(|error| error.to_string())?;
    files.sort_unstable();
    let mut paths: Vec<_> = files.iter().map(|path| root.join(path)).collect();
    paths.extend(["training.csv", "training.col"].map(|name| directory.join(name)));
    paths.extend((0..BATCHES).map(|batch| directory.join(format!("answers-{batch}.csv"))));
    let mut crc = crc32fast::Hasher::new();
    for path in paths {
        crc.update(&fs::read(path).map_err(|error| error.to_string())?);
    }
    Ok(crc.finalize())
}

/// Runs the benchmark with `size` events, and gives its result line.
pub fn run(size: i64, directory: &Path) -> Result<String, String> {
    let mut generator = Generator {
        directory,
        random: Random(97),
        size,
        users: size / 100 + 10,
        items: size / 1000 + 20,
    };
    generator.write_all().map_err(|error| error.to_string())?;
    let store = directory.join("store");
    if store.exists() {
        fs::remove_dir_all(&store).map_err(|error| error.to_string())?;
    }

    let mut script = "apply \"first.features\"\n".to_string();
    script.extend((0..BATCHES).map(batch_commands));
    script.push_str(LAST_COMMANDS);
    let mut session = Session::open(directory);
    let mut out = Vec::new();
    for line in script.lines() {
        session.run_line(line, &mut out);
    }

    let state = session.state().ok_or("the store is not open")?;
    let stored: usize = state.sources.iter().map(|source| source.events()).sum();
    let offline: usize = state.views.iter().map(|view| view.rows()).sum();
    let training = ColumnFile::open(&directory.join("training.col"));
    let training = training.map_err(|error| error.to_string())?.rows();
    Ok(format!(
        "feature_store events={size} stored={stored} offline={offline} training={training} files={} checksum={}",
        files_crc(directory)?,
        fnv1a(&out)
    ))
}

//! Turns a table of customers into a matrix of numbers for training a model.
//!
//! Reads the bytes of the file once, straight into columns, with a parser for the plain
//! decimals it holds. A category is a small number from the start, and the medians come
//! from a selection instead of a sort.
use memchr::memchr;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::time::Instant;

const CITIES: [&str; 10] = [
    "Lagos",
    "Paris",
    "\"St. John's, NL\"",
    "Osaka",
    "São Paulo",
    "Leeds",
    "\"Portland, OR\"",
    "Accra",
    "Pune",
    "",
];
const PLANS: [&str; 4] = ["free", "basic", "team", "company"];
const LIMIT: f64 = 3.0;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// One in ten ages, incomes and balances is missing.
fn write_table(path: &str, rows: usize, rng: &mut Rng) -> io::Result<()> {
    let mut file = BufWriter::new(File::create(path)?);
    writeln!(file, "customer,age,income,balance,visits,city,plan,label")?;
    for row in 0..rows {
        write!(file, "{row},")?;
        if rng.next() % 10 != 0 {
            write!(file, "{}", 18 + rng.next() % 70)?;
        }
        write!(file, ",")?;
        if rng.next() % 10 != 0 {
            let whole = rng.next() % 1000 * (rng.next() % 1000);
            write!(file, "{whole}.{:02}", rng.next() % 100)?;
        }
        write!(file, ",")?;
        if rng.next() % 10 != 0 {
            write!(file, "{}.{}", rng.next() % 20000 - 5000, rng.next() % 10)?;
        }
        let visits = rng.next() % 40;
        let city = rng.next();
        let city = CITIES[(city % (1 + rng.next() % 10)) as usize];
        let plan = PLANS[(rng.next() % 4) as usize];
        writeln!(file, ",{visits},{city},{plan},{}", rng.next() % 2)?;
    }
    file.flush()
}

struct Fields<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Fields<'a> {
    /// The next field without its quotes. Doubled quotes are not expected.
    fn next(&mut self) -> io::Result<&'a [u8]> {
        let rest = &self.data[self.at..];
        let bad = || io::Error::other("a field does not end");
        if rest.first() == Some(&b'"') {
            let end = 1 + memchr(b'"', &rest[1..]).ok_or_else(bad)?;
            if !matches!(rest.get(end + 1), Some(b',' | b'\n')) {
                return Err(io::Error::other("a quoted field goes on"));
            }
            self.at += end + 2;
            return Ok(&rest[1..end]);
        }
        let end = rest
            .iter()
            .position(|&byte| byte == b',' || byte == b'\n')
            .ok_or_else(bad)?;
        self.at += end + 1;
        Ok(&rest[..end])
    }
}

/// Reads a decimal such as -12.5. An empty field is NaN.
fn number(text: &[u8]) -> io::Result<f64> {
    if text.is_empty() {
        return Ok(f64::NAN);
    }
    let digits = text.strip_prefix(b"-").unwrap_or(text);
    let mut value = 0i64;
    let mut after = None;
    for (place, &byte) in digits.iter().enumerate() {
        match byte {
            b'0'..=b'9' => value = value * 10 + (byte - b'0') as i64,
            b'.' if after.is_none() => after = Some(digits.len() - place - 1),
            _ => return Err(io::Error::other("a field is not a number")),
        }
    }
    let value = value as f64 / [1.0, 10.0, 100.0, 1000.0][after.unwrap_or(0)];
    Ok(if digits.len() < text.len() {
        -value
    } else {
        value
    })
}

/// The categories met so far. A field holds the place of its own.
#[derive(Default)]
struct Category<'a> {
    names: Vec<&'a [u8]>,
    values: Vec<u8>,
}

impl<'a> Category<'a> {
    fn push(&mut self, text: &'a [u8]) {
        let name = if text.is_empty() { b"unknown" } else { text };
        let place = self.names.iter().position(|known| *known == name);
        let place = place.unwrap_or_else(|| {
            self.names.push(name);
            self.names.len() - 1
        });
        self.values
            .push(u8::try_from(place).expect("at most 256 categories"));
    }
}

#[derive(Default)]
struct Table<'a> {
    numbers: [Vec<f64>; 4],
    categories: [Category<'a>; 2],
    labels: Vec<f32>,
}

fn read_table(data: &[u8]) -> io::Result<Table<'_>> {
    let mut table = Table::default();
    let start = memchr(b'\n', data).map_or(data.len(), |end| end + 1);
    let mut fields = Fields { data, at: start };
    while fields.at < data.len() {
        fields.next()?;
        for column in &mut table.numbers {
            column.push(number(fields.next()?)?);
        }
        for column in &mut table.categories {
            column.push(fields.next()?);
        }
        table.labels.push((fields.next()? == b"1") as u8 as f32);
    }
    Ok(table)
}

/// The median of the numbers that are present, and how many there are.
fn median(values: &[f64]) -> (f64, usize) {
    let mut present: Vec<f64> = values.iter().copied().filter(|v| !v.is_nan()).collect();
    let count = present.len();
    let (below, &mut upper, _) = present.select_nth_unstable_by(count / 2, f64::total_cmp);
    if count % 2 == 1 {
        return (upper, count);
    }
    let lower = below.iter().copied().fold(f64::MIN, f64::max);
    ((lower + upper) / 2.0, count)
}

/// Adds up in lanes, so that the compiler can use SIMD.
fn lane_sum(values: &[f64], f: impl Fn(f64) -> f64) -> f64 {
    let (parts, rest) = values.as_chunks::<8>();
    let mut lanes = [0.0; 8];
    for part in parts {
        for (lane, &value) in lanes.iter_mut().zip(part) {
            *lane += f(value);
        }
    }
    lanes.iter().sum::<f64>() + rest.iter().map(|&value| f(value)).sum::<f64>()
}

#[derive(Default)]
struct Features {
    name_bytes: usize,
    columns: Vec<Vec<f32>>,
    gaps: usize,
    clipped: usize,
}

impl Features {
    fn add_number(&mut self, name: &str, values: &mut [f64]) {
        let (middle, present) = median(values);
        let gaps = values.len() - present;
        let marks = (gaps > 0).then(|| values.iter().map(|v| v.is_nan() as u8 as f32).collect());
        for value in &mut *values {
            *value = if value.is_nan() { middle } else { *value };
        }
        let mean = lane_sum(values, |value| value) / values.len() as f64;
        let squares = lane_sum(values, |value| (value - mean) * (value - mean));
        let scale = (squares / (values.len() - 1) as f64).sqrt().recip();
        let mut clipped = 0u64;
        let column = values
            .iter()
            .map(|value| {
                let scaled = (value - mean) * scale;
                clipped += (scaled.abs() > LIMIT) as u64;
                scaled.clamp(-LIMIT, LIMIT) as f32
            })
            .collect();
        self.clipped += clipped as usize;
        self.name_bytes += name.len();
        self.columns.push(column);
        if let Some(marks) = marks {
            self.gaps += gaps;
            self.name_bytes += name.len() + "_missing".len();
            self.columns.push(marks);
        }
    }

    fn add_category(&mut self, name: &str, category: &Category) {
        let mut order: Vec<u8> = (0..category.names.len() as u8).collect();
        order.sort_by_key(|&place| category.names[place as usize]);
        for place in order {
            self.name_bytes += name.len() + 1 + category.names[place as usize].len();
            let column = category.values.iter();
            self.columns
                .push(column.map(|&value| (value == place) as u8 as f32).collect());
        }
    }
}

fn report(features: &Features, labels: &[f32]) {
    let positive = labels.iter().filter(|&&label| label == 1.0).count();
    let mut squares = 0.0;
    let mut link = 0.0;
    for (place, column) in features.columns.iter().enumerate() {
        let mut sum = 0.0;
        // Sums of 1024 floats lose too little to change the printed digits.
        for (values, labels) in column.chunks(1024).zip(labels.chunks(1024)) {
            let mut lanes = [[0.0f32; 8]; 2];
            for (values, labels) in values.chunks(8).zip(labels.chunks(8)) {
                for (lane, (&value, &label)) in values.iter().zip(labels).enumerate() {
                    lanes[0][lane] += value * value;
                    lanes[1][lane] += value * label;
                }
            }
            squares += lanes[0].iter().sum::<f32>() as f64;
            sum += lanes[1].iter().sum::<f32>() as f64;
        }
        link += sum / positive as f64 * (place + 1) as f64;
    }
    let rows = labels.len();
    println!(
        "csv_features rows={rows} features={} name_bytes={} gaps={} clipped={} positive={positive} square={:.3} link={link:.4}",
        features.columns.len(),
        features.name_bytes,
        features.gaps,
        features.clipped,
        squares / rows as f64
    );
}

fn main() -> io::Result<()> {
    let directory = std::env::args().nth(1).unwrap();
    let rows = std::env::args().nth(2).unwrap().parse().unwrap();
    let path = format!("{directory}/customers.csv");
    write_table(&path, rows, &mut Rng { state: 308 })?;
    let started = Instant::now();
    let data = fs::read(&path)?;
    let mut table = read_table(&data)?;
    let mut features = Features::default();
    for (name, values) in ["age", "income", "balance", "visits"]
        .iter()
        .zip(&mut table.numbers)
    {
        features.add_number(name, values);
    }
    features.add_category("city", &table.categories[0]);
    features.add_category("plan", &table.categories[1]);
    report(&features, &table.labels);
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    Ok(())
}

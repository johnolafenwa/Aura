//! Turns a table of customers into a matrix of numbers for training a model.
//!
//! Gaps in number columns get the median and a column that marks them. Numbers are scaled
//! to mean 0 and deviation 1 and clipped, and each category becomes a column of zeros and
//! ones. Writing the table is not timed as work.
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap};
use std::fs::File;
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

#[derive(Deserialize)]
struct Row {
    age: Option<f64>,
    income: Option<f64>,
    balance: Option<f64>,
    visits: Option<f64>,
    city: String,
    plan: String,
    label: i64,
}

#[derive(Default)]
struct Table {
    age: Vec<Option<f64>>,
    income: Vec<Option<f64>>,
    balance: Vec<Option<f64>>,
    visits: Vec<Option<f64>>,
    city: Vec<String>,
    plan: Vec<String>,
    labels: Vec<i64>,
}

fn category(text: String) -> String {
    if text.is_empty() {
        "unknown".to_string()
    } else {
        text
    }
}

fn read_table(path: &str) -> csv::Result<Table> {
    let mut table = Table::default();
    for row in csv::Reader::from_path(path)?.deserialize() {
        let row: Row = row?;
        table.age.push(row.age);
        table.income.push(row.income);
        table.balance.push(row.balance);
        table.visits.push(row.visits);
        table.city.push(category(row.city));
        table.plan.push(category(row.plan));
        table.labels.push(row.label);
    }
    Ok(table)
}

fn median(values: &[f64]) -> f64 {
    let mut ordered = values.to_vec();
    ordered.sort_by(f64::total_cmp);
    let middle = ordered.len() / 2;
    if ordered.len() % 2 == 1 {
        ordered[middle]
    } else {
        (ordered[middle - 1] + ordered[middle]) / 2.0
    }
}

#[derive(Default)]
struct Features {
    names: Vec<String>,
    columns: Vec<Vec<f32>>,
    gaps: usize,
    clipped: usize,
}

impl Features {
    /// Adds the scaled column, and one that marks its gaps if it has any.
    fn add_number(&mut self, name: &str, values: &[Option<f64>]) {
        let present: Vec<f64> = values.iter().flatten().copied().collect();
        let middle = median(&present);
        let filled: Vec<f64> = values.iter().map(|value| value.unwrap_or(middle)).collect();
        let mean = filled.iter().sum::<f64>() / filled.len() as f64;
        let squares: f64 = filled.iter().map(|value| (value - mean).powi(2)).sum();
        let deviation = (squares / (filled.len() - 1) as f64).sqrt();
        let scaled: Vec<f64> = filled
            .iter()
            .map(|value| (value - mean) / deviation)
            .collect();
        self.clipped += scaled.iter().filter(|value| value.abs() > LIMIT).count();
        self.names.push(name.to_string());
        self.columns.push(
            scaled
                .iter()
                .map(|value| value.clamp(-LIMIT, LIMIT) as f32)
                .collect(),
        );
        let gaps = values.len() - present.len();
        if gaps > 0 {
            self.gaps += gaps;
            self.names.push(format!("{name}_missing"));
            self.columns.push(
                values
                    .iter()
                    .map(|value| value.is_none() as u8 as f32)
                    .collect(),
            );
        }
    }

    /// One column for each category, in alphabetical order.
    fn add_category(&mut self, name: &str, values: &[String]) {
        let seen: BTreeSet<&str> = values.iter().map(String::as_str).collect();
        let mut places = HashMap::new();
        let mut columns = Vec::new();
        for value in seen {
            self.names.push(format!("{name}_{value}"));
            places.insert(value, columns.len());
            columns.push(vec![0.0; values.len()]);
        }
        for (i, value) in values.iter().enumerate() {
            columns[places[value.as_str()]][i] = 1.0;
        }
        self.columns.extend(columns);
    }
}

fn build(table: &Table) -> Features {
    let mut features = Features::default();
    features.add_number("age", &table.age);
    features.add_number("income", &table.income);
    features.add_number("balance", &table.balance);
    features.add_number("visits", &table.visits);
    features.add_category("city", &table.city);
    features.add_category("plan", &table.plan);
    features
}

/// The mean of each feature over the customers with label 1, weighted by its place.
fn report(features: &Features, labels: &[i64]) {
    let positive: i64 = labels.iter().sum();
    let mut squares = 0.0;
    let mut link = 0.0;
    for (place, column) in features.columns.iter().enumerate() {
        let mut sum = 0.0;
        for (&value, &label) in column.iter().zip(labels) {
            let value = value as f64;
            squares += value * value;
            if label == 1 {
                sum += value;
            }
        }
        link += sum / positive as f64 * (place + 1) as f64;
    }
    let rows = labels.len();
    println!(
        "csv_features rows={rows} features={} name_bytes={} gaps={} clipped={} positive={positive} square={:.3} link={link:.4}",
        features.names.len(),
        features.names.iter().map(String::len).sum::<usize>(),
        features.gaps,
        features.clipped,
        squares / rows as f64
    );
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let directory = std::env::args().nth(1).unwrap();
    let rows = std::env::args().nth(2).unwrap().parse()?;
    let path = format!("{directory}/customers.csv");
    write_table(&path, rows, &mut Rng { state: 308 })?;
    let started = Instant::now();
    let table = read_table(&path)?;
    let features = build(&table);
    report(&features, &table.labels);
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    Ok(())
}

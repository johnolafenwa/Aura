//! Keeps the numbers that a serving system shows about itself: requests by route and
//! code, latency histograms and percentiles of the last minute, as Prometheus text.
//!
//! Each second the oldest second leaves the window and slow routes raise an alert.
//! Every 15 seconds a scraper asks for the text.
use std::collections::BTreeMap;
use std::fmt::{Result, Write};

const WINDOW: usize = 60;
const SCRAPE_EVERY: usize = 15;
/// Each doubling of the latency has this many buckets in the window.
const FINE: u64 = 16;
const FINE_BUCKETS: usize = 400;

/// The routes, their usual latency and the limit for the slowest 1% in microseconds.
const ROUTES: [(&str, u64, u64); 8] = [
    ("/v1/chat/completions", 90000, 1900000),
    ("/v1/completions", 60000, 1270000),
    ("/v1/embeddings", 7000, 148000),
    ("/v1/rerank", 12000, 255000),
    ("/v1/models", 700, 14700),
    ("/v1/files/\"raw\"", 25000, 530000),
    ("/v1/batches", 3000, 63500),
    ("/health", 90, 1900),
];

/// The upper ends of the histogram buckets in microseconds, and as Prometheus writes
/// them.
const BOUNDS: [(u64, &str); 11] = [
    (1000, "0.001"),
    (2500, "0.0025"),
    (5000, "0.005"),
    (10000, "0.01"),
    (25000, "0.025"),
    (50000, "0.05"),
    (100000, "0.1"),
    (250000, "0.25"),
    (500000, "0.5"),
    (1000000, "1"),
    (2500000, "2.5"),
];

struct Rng {
    state: u64,
}

impl Rng {
    fn next(&mut self) -> u64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// Counts since the start. The last bucket has no upper end.
#[derive(Default)]
struct Histogram {
    buckets: [u64; BOUNDS.len() + 1],
    total: u64,
    count: u64,
}

impl Histogram {
    fn observe(&mut self, value: u64) {
        self.buckets[BOUNDS.partition_point(|(bound, _)| *bound < value)] += 1;
        self.total += value;
        self.count += 1;
    }
}

/// Fine counts for each of the last seconds, and their sum.
struct Window {
    seconds: Vec<Vec<u64>>,
    sum: Vec<u64>,
    count: u64,
}

impl Window {
    fn new() -> Self {
        Self {
            seconds: vec![vec![0; FINE_BUCKETS]; WINDOW],
            sum: vec![0; FINE_BUCKETS],
            count: 0,
        }
    }

    fn observe(&mut self, second: usize, value: u64) {
        let bucket = fine_bucket(value);
        self.seconds[second % WINDOW][bucket] += 1;
        self.sum[bucket] += 1;
        self.count += 1;
    }

    /// Clears the place of a new second.
    fn advance(&mut self, second: usize) {
        for (old, sum) in self.seconds[second % WINDOW].iter_mut().zip(&mut self.sum) {
            *sum -= *old;
            self.count -= *old;
            *old = 0;
        }
    }

    /// The upper end of the bucket that holds this share of all requests.
    fn percentile(&self, percent: u64) -> u64 {
        let wanted = (self.count * percent).div_ceil(100);
        let mut seen = 0;
        for (bucket, count) in self.sum.iter().enumerate() {
            seen += count;
            if seen >= wanted && seen > 0 {
                return fine_end(bucket as u64);
            }
        }
        0
    }
}

/// Small values have a bucket each. Above that, a bucket holds values that share their
/// highest five bits.
fn fine_bucket(value: u64) -> usize {
    let halvings = value.max(1).ilog2().saturating_sub(4) as u64;
    (halvings * FINE + (value >> halvings)) as usize
}

fn fine_end(bucket: u64) -> u64 {
    if bucket < 2 * FINE {
        return bucket;
    }
    let halvings = bucket / FINE - 1;
    let top = bucket % FINE + FINE;
    ((top + 1) << halvings) - 1
}

struct Route {
    name: String,
    limit: u64,
    histogram: Histogram,
    window: Window,
}

impl Route {
    fn observe(&mut self, second: usize, latency: u64) {
        self.histogram.observe(latency);
        self.window.observe(second, latency);
    }

    /// Moves to a new second and tells if the last minute was too slow.
    fn advance(&mut self, second: usize) -> bool {
        let slow = self.window.count >= 100 && self.window.percentile(99) > self.limit;
        self.window.advance(second);
        slow
    }
}

struct Metrics {
    routes: Vec<Route>,
    /// How often each route answered with each code.
    codes: BTreeMap<(usize, u16), u64>,
    alerts: usize,
}

impl Metrics {
    fn new() -> Self {
        let routes = ROUTES.iter().map(|&(name, _, limit)| Route {
            name: name.to_string(),
            limit,
            histogram: Histogram::default(),
            window: Window::new(),
        });
        Self {
            routes: routes.collect(),
            codes: BTreeMap::new(),
            alerts: 0,
        }
    }

    fn observe(&mut self, second: usize, route: usize, code: u16, latency: u64) {
        self.routes[route].observe(second, latency);
        *self.codes.entry((route, code)).or_default() += 1;
    }

    fn advance(&mut self, second: usize) {
        for route in &mut self.routes {
            self.alerts += usize::from(route.advance(second));
        }
    }

    /// Writes everything in the Prometheus text format.
    fn render(&self, text: &mut String) -> Result {
        writeln!(text, "# HELP requests_total Requests by route and code.")?;
        writeln!(text, "# TYPE requests_total counter")?;
        for ((route, code), count) in &self.codes {
            let name = escape(&self.routes[*route].name);
            writeln!(
                text,
                "requests_total{{route=\"{name}\",code=\"{code}\"}} {count}"
            )?;
        }
        writeln!(text, "# HELP latency_seconds Time to answer a request.")?;
        writeln!(text, "# TYPE latency_seconds histogram")?;
        for route in &self.routes {
            let name = escape(&route.name);
            let mut below = 0;
            for ((_, bound), count) in BOUNDS.iter().zip(&route.histogram.buckets) {
                below += count;
                writeln!(
                    text,
                    "latency_seconds_bucket{{route=\"{name}\",le=\"{bound}\"}} {below}"
                )?;
            }
            let count = route.histogram.count;
            let total = seconds(route.histogram.total);
            writeln!(
                text,
                "latency_seconds_bucket{{route=\"{name}\",le=\"+Inf\"}} {count}"
            )?;
            writeln!(text, "latency_seconds_sum{{route=\"{name}\"}} {total}")?;
            writeln!(text, "latency_seconds_count{{route=\"{name}\"}} {count}")?;
        }
        writeln!(
            text,
            "# HELP recent_latency_seconds Time to answer in the last minute."
        )?;
        writeln!(text, "# TYPE recent_latency_seconds gauge")?;
        for route in &self.routes {
            let name = escape(&route.name);
            for percent in [50, 95, 99] {
                let value = seconds(route.window.percentile(percent));
                writeln!(
                    text,
                    "recent_latency_seconds{{route=\"{name}\",quantile=\"0.{percent}\"}} {value}"
                )?;
            }
        }
        Ok(())
    }
}

/// Microseconds as seconds with six digits.
fn seconds(microseconds: u64) -> String {
    format!("{}.{:06}", microseconds / 1000000, microseconds % 1000000)
}

fn escape(label: &str) -> String {
    label
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

/// A few requests take much longer than usual.
fn make_latency(route: usize, rng: &mut Rng) -> u64 {
    let chance = rng.next() % 1000;
    let slow = chance * chance / 1000 * chance / 1000 * chance / 1000;
    ROUTES[route].1 * (500 + chance + slow * 20) / 1000
}

fn make_code(rng: &mut Rng) -> u16 {
    match rng.next() % 100 {
        0..95 => 200,
        95..98 => 429,
        98 => 400,
        _ => 500,
    }
}

fn main() {
    let requests: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let rate: u64 = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 7401 };
    let mut metrics = Metrics::new();
    let mut now = 0;
    let mut second = 0;
    let mut scrapes = 0;
    let mut bytes = 0;
    let mut checksum = 0;
    for _ in 0..requests {
        now += rng.next() % (2000000 / rate);
        while (now / 1000000) as usize > second {
            second += 1;
            if second.is_multiple_of(SCRAPE_EVERY) {
                let mut text = String::new();
                metrics.render(&mut text).unwrap();
                scrapes += 1;
                bytes += text.len();
                for byte in text.bytes() {
                    checksum = (checksum * 31 + byte as u64) % 1000000007;
                }
            }
            metrics.advance(second);
        }
        let spread = rng.next() as usize % 64;
        // Some routes get far more requests than others.
        let route = if spread < 32 { spread % 8 } else { spread % 3 };
        let latency = make_latency(route, &mut rng);
        let code = make_code(&mut rng);
        metrics.observe(second, route, code, latency);
    }
    println!(
        "latency_metrics requests={requests} seconds={second} scrapes={scrapes} bytes={bytes} alerts={} checksum={checksum}",
        metrics.alerts
    );
}

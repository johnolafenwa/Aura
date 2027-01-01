//! Keeps the numbers that a serving system shows about itself: requests by route and
//! code, latency histograms and percentiles of the last minute, as Prometheus text.
//!
//! A request only adds to one list of counts for its route and second. The text is made
//! from pieces that were put together at the start.
use itoa::Buffer;

const WINDOW: usize = 60;
const SCRAPE_EVERY: usize = 15;
/// Each doubling of the latency has this many buckets in the window.
const FINE: u64 = 16;
const FINE_BUCKETS: usize = 400;
const CODES: [u16; 4] = [200, 400, 429, 500];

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

/// The counts of one route.
struct Route {
    limit: u64,
    codes: [u64; CODES.len()],
    buckets: [u64; BOUNDS.len() + 1],
    total: u64,
    count: u64,
    /// The fine counts of the last minute and of each second in it.
    sum: [u32; FINE_BUCKETS],
    recent: u32,
    seconds: [[u32; FINE_BUCKETS]; WINDOW],
    /// The start of each line of text, in the order of the lines.
    code_lines: Vec<String>,
    histogram_lines: Vec<String>,
    recent_lines: Vec<String>,
}

impl Route {
    fn new(name: &str, limit: u64) -> Self {
        let name = name.replace('\\', "\\\\").replace('"', "\\\"");
        let name = name.replace('\n', "\\n");
        let bounds = BOUNDS.iter().map(|(_, bound)| *bound).chain(["+Inf"]);
        let mut histogram_lines: Vec<String> = bounds
            .map(|bound| format!("latency_seconds_bucket{{route=\"{name}\",le=\"{bound}\"}} "))
            .collect();
        for end in ["sum", "count"] {
            histogram_lines.push(format!("latency_seconds_{end}{{route=\"{name}\"}} "));
        }
        let code_line = |code| format!("requests_total{{route=\"{name}\",code=\"{code}\"}} ");
        let recent_line = |percent| {
            format!("recent_latency_seconds{{route=\"{name}\",quantile=\"0.{percent}\"}} ")
        };
        Self {
            limit,
            codes: [0; CODES.len()],
            buckets: [0; BOUNDS.len() + 1],
            total: 0,
            count: 0,
            sum: [0; FINE_BUCKETS],
            recent: 0,
            seconds: [[0; FINE_BUCKETS]; WINDOW],
            code_lines: CODES.map(code_line).to_vec(),
            histogram_lines,
            recent_lines: [50, 95, 99].map(recent_line).to_vec(),
        }
    }

    #[inline(always)]
    fn observe(&mut self, second: usize, code: usize, latency: u64) {
        let bucket: usize = BOUNDS
            .iter()
            .map(|(end, _)| (*end < latency) as usize)
            .sum();
        self.codes[code] += 1;
        self.buckets[bucket] += 1;
        self.total += latency;
        self.seconds[second % WINDOW][fine_bucket(latency)] += 1;
    }

    /// Adds the counts of the second that just ended.
    fn finish(&mut self, second: usize) {
        let mut added = 0;
        for (sum, new) in self.sum.iter_mut().zip(&self.seconds[second % WINDOW]) {
            *sum += new;
            added += new;
        }
        self.recent += added;
        self.count += added as u64;
    }

    /// Clears the place of a new second and tells if the last minute was too slow.
    fn advance(&mut self, second: usize) -> bool {
        let slow = self.recent >= 100 && self.percentile(99) > self.limit;
        let mut removed = 0;
        for (sum, old) in self.sum.iter_mut().zip(&mut self.seconds[second % WINDOW]) {
            *sum -= *old;
            removed += *old;
            *old = 0;
        }
        self.recent -= removed;
        slow
    }

    fn percentile(&self, percent: u64) -> u64 {
        if self.recent == 0 {
            return 0;
        }
        let wanted = (self.recent as u64 * percent).div_ceil(100) as u32;
        let mut seen = 0;
        let mut start = 0;
        for eight in self.sum.as_chunks::<8>().0 {
            let more: u32 = eight.iter().sum();
            if seen + more >= wanted {
                break;
            }
            seen += more;
            start += 8;
        }
        for (bucket, count) in self.sum.iter().enumerate().skip(start) {
            seen += count;
            if seen >= wanted {
                return fine_end(bucket as u64);
            }
        }
        0
    }
}

fn line(text: &mut String, start: &str, count: u64) {
    text.push_str(start);
    text.push_str(Buffer::new().format(count));
    text.push('\n');
}

/// Writes microseconds as seconds with six digits.
fn seconds_line(text: &mut String, start: &str, microseconds: u64) {
    text.push_str(start);
    text.push_str(Buffer::new().format(microseconds / 1000000));
    text.push('.');
    // The 1 in front keeps the zeros.
    text.push_str(&Buffer::new().format(microseconds % 1000000 + 1000000)[1..]);
    text.push('\n');
}

/// Writes everything in the Prometheus text format.
fn render(routes: &[Route], text: &mut String) {
    text.clear();
    text.push_str("# HELP requests_total Requests by route and code.\n");
    text.push_str("# TYPE requests_total counter\n");
    for route in routes {
        for (start, count) in route.code_lines.iter().zip(route.codes) {
            if count > 0 {
                line(text, start, count);
            }
        }
    }
    text.push_str("# HELP latency_seconds Time to answer a request.\n");
    text.push_str("# TYPE latency_seconds histogram\n");
    for route in routes {
        let mut below = 0;
        for (start, count) in route.histogram_lines.iter().zip(route.buckets) {
            below += count;
            line(text, start, below);
        }
        let [.., total, count] = route.histogram_lines.as_slice() else {
            unreachable!("every route has these lines");
        };
        seconds_line(text, total, route.total);
        line(text, count, route.count);
    }
    text.push_str("# HELP recent_latency_seconds Time to answer in the last minute.\n");
    text.push_str("# TYPE recent_latency_seconds gauge\n");
    for route in routes {
        for (start, percent) in route.recent_lines.iter().zip([50, 95, 99]) {
            seconds_line(text, start, route.percentile(percent));
        }
    }
}

/// Six bytes fit before a remainder is needed.
fn add_bytes(mut checksum: u64, text: &str) -> u64 {
    let (sixes, rest) = text.as_bytes().as_chunks::<6>();
    for [a, b, c, d, e, f] in sixes {
        let [a, b, c, d, e, f] = [a, b, c, d, e, f].map(|byte| *byte as u64);
        let left = (a * 31 + b) * 31 + c;
        let right = (d * 31 + e) * 31 + f;
        checksum = (checksum * 887503681 + left * 29791 + right) % 1000000007;
    }
    for byte in rest {
        checksum = (checksum * 31 + *byte as u64) % 1000000007;
    }
    checksum
}

/// A few requests take much longer than usual.
fn make_latency(route: usize, rng: &mut Rng) -> u64 {
    let chance = rng.next() % 1000;
    let slow = chance * chance / 1000 * chance / 1000 * chance / 1000;
    ROUTES[route].1 * (500 + chance + slow * 20) / 1000
}

/// The place of the code in CODES.
fn make_code(rng: &mut Rng) -> usize {
    match rng.next() % 100 {
        0..95 => 0,
        95..98 => 2,
        98 => 1,
        _ => 3,
    }
}

fn main() {
    let requests: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let rate: u64 = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 7401 };
    let mut routes: Vec<Route> = ROUTES
        .iter()
        .map(|(name, _, limit)| Route::new(name, *limit))
        .collect();
    let mut text = String::new();
    let mut alerts = 0;
    let mut now = 0;
    let mut second = 0;
    let mut scrapes = 0;
    let mut bytes = 0;
    let mut checksum = 0;
    for _ in 0..requests {
        now += rng.next() % (2000000 / rate);
        while (now / 1000000) as usize > second {
            for route in &mut routes {
                route.finish(second);
            }
            second += 1;
            if second.is_multiple_of(SCRAPE_EVERY) {
                render(&routes, &mut text);
                scrapes += 1;
                bytes += text.len();
                checksum = add_bytes(checksum, &text);
            }
            for route in &mut routes {
                alerts += usize::from(route.advance(second));
            }
        }
        let spread = rng.next() as usize % 64;
        // Some routes get far more requests than others.
        let route = if spread < 32 { spread % 8 } else { spread % 3 };
        let latency = make_latency(route, &mut rng);
        let code = make_code(&mut rng);
        routes[route].observe(second, code, latency);
    }
    println!(
        "latency_metrics requests={requests} seconds={second} scrapes={scrapes} bytes={bytes} alerts={alerts} checksum={checksum}"
    );
}

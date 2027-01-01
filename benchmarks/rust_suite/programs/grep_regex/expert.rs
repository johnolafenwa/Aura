//! Searches a service log with ripgrep's own search crates. They search the
//! whole buffer for the literals inside a pattern and find lines only at a match.
use grep_regex::RegexMatcherBuilder;
use grep_searcher::{Searcher, SearcherBuilder, Sink, SinkMatch};

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

const PATTERNS: [&str; 5] = [
    r"(?i)error (billing|login)-1\d ",
    r"id=\d*777\d* took=[1-9]\d\dms$",
    r"\b(reset|expired|drained)\b.*took=8\d\d",
    r"(WARN|ERROR) \w+-3[0-5] retrying",
    r"08:59:[0-5][0-9] \S+ storage",
];

fn generate(blocks: usize) -> String {
    let services = ["billing", "search", "login", "gateway", "storage", "mailer"];
    let levels = ["INFO", "INFO", "INFO", "DEBUG", "WARN", "ERROR"];
    let events = [
        "request finished",
        "cache refreshed",
        "retrying upstream call",
        "connection reset by peer",
        "queue drained",
        "session expired",
        "disk quota at 91%",
    ];
    let mut rng = Rng { state: 41 };
    let mut block = String::new();
    for id in 0..4000 {
        let r = rng.next();
        let event = r / 36 % 60;
        block.push_str(&format!(
            "2026-12-31T08:{:02}:{:02} {} {}-{} {} id={r} took={}ms\n",
            id / 60 % 60,
            id % 60,
            levels[(r / 6 % 6) as usize],
            services[(r % 6) as usize],
            r % 40,
            events[if event < 7 { event as usize } else { 0 }],
            r / 7 % 900,
        ));
    }
    block.repeat(blocks)
}

/// Adds up the matching lines.
#[derive(Default)]
struct Totals {
    matched: u64,
    line_numbers: u64,
    bytes: usize,
}

impl Sink for &mut Totals {
    type Error = std::io::Error;

    fn matched(&mut self, _: &Searcher, found: &SinkMatch<'_>) -> Result<bool, Self::Error> {
        self.matched += 1;
        self.line_numbers += found.line_number().unwrap();
        self.bytes += found.bytes().len() - 1;
        Ok(true)
    }
}

fn main() {
    let blocks: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let text = generate(blocks);
    let mut totals = Totals::default();
    let mut searcher = SearcherBuilder::new().line_number(true).build();
    for pattern in PATTERNS {
        let matcher = RegexMatcherBuilder::new()
            .line_terminator(Some(b'\n'))
            .build(pattern)
            .unwrap();
        searcher
            .search_slice(&matcher, text.as_bytes(), &mut totals)
            .unwrap();
    }
    println!(
        "grep_regex bytes={} lines={} matched={} line_numbers={} matched_bytes={}",
        text.len(),
        memchr::memchr_iter(b'\n', text.as_bytes()).count(),
        totals.matched,
        totals.line_numbers,
        totals.bytes
    );
}

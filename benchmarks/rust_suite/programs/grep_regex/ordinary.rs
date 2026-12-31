//! Searches a service log with the regex crate, line by line.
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

fn main() {
    let blocks: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let text = generate(blocks);
    let mut matched = 0;
    let mut line_numbers = 0;
    let mut bytes = 0;
    for pattern in PATTERNS {
        let expression = regex::Regex::new(pattern).unwrap();
        for (number, line) in text.lines().enumerate() {
            if expression.is_match(line) {
                matched += 1;
                line_numbers += number + 1;
                bytes += line.len();
            }
        }
    }
    println!(
        "grep_regex bytes={} lines={} matched={matched} line_numbers={line_numbers} matched_bytes={bytes}",
        text.len(),
        text.lines().count()
    );
}

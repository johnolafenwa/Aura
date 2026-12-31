//! Finds slow and failed requests in a web server's log with a regular expression.
use regex::Regex;
use std::cmp::Reverse;
use std::collections::HashMap;

const METHODS: [&str; 4] = ["GET", "POST", "PUT", "DELETE"];
const PATHS: [&str; 6] = [
    "/",
    "/login",
    "/api/users",
    "/api/orders",
    "/static/app.js",
    "/search?q=shoes",
];
const STATUSES: [i64; 6] = [200, 200, 200, 304, 404, 500];

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

impl Rng {
    fn below(&mut self, limit: i64) -> usize {
        (self.next() % limit) as usize
    }
}

fn make_log(lines: usize, rng: &mut Rng) -> String {
    let mut out = Vec::new();
    for i in 0..lines {
        let address = format!("10.{}.{}.{}", rng.below(4), rng.below(256), rng.below(256));
        let method = METHODS[rng.below(4)];
        let path = PATHS[rng.below(6)];
        let status = STATUSES[rng.below(6)];
        out.push(format!(
            "{address} - [{:02}:{:02}:{:02}] \"{method} {path} HTTP/1.1\" {status} {} {}ms",
            i / 3600 % 24,
            i / 60 % 60,
            i % 60,
            rng.below(90000),
            rng.below(3000)
        ));
        if rng.below(20) == 0 {
            out.push("-- worker restarted --".to_string());
        }
    }
    out.join("\n")
}

fn main() {
    let lines: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 149 };
    let log = make_log(lines, &mut rng);
    let pattern =
        Regex::new(r#"^(\S+) - \[([\d:]+)\] "(\w+) (\S+) [^"]+" (\d{3}) (\d+) (\d+)ms$"#).unwrap();
    let mut matched = 0;
    let mut failed: HashMap<String, i64> = HashMap::new();
    let mut slow = 0;
    let mut bytes = 0;
    for line in log.lines() {
        let Some(found) = pattern.captures(line) else {
            continue;
        };
        matched += 1;
        bytes += found[6].parse::<i64>().unwrap();
        if found[7].parse::<i64>().unwrap() > 2500 {
            slow += 1;
        }
        if found[5].starts_with('5') {
            *failed.entry(found[4].to_string()).or_insert(0) += 1;
        }
    }
    let mut worst: Vec<(String, i64)> = failed.into_iter().collect();
    worst.sort();
    worst.sort_by_key(|(_, count)| Reverse(*count));
    println!(
        "log_scan lines={lines} matched={matched} bytes={bytes} slow={slow} worst={}:{}",
        worst[0].0, worst[0].1
    );
}

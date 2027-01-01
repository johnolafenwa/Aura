//! Finds slow and failed requests in a web server's log by cutting each line at its
//! spaces, from both ends, without a regular expression.
use hashbrown::HashMap;
use std::fmt::Write;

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
    let mut out = String::with_capacity(lines * 80);
    for i in 0..lines {
        let (a, b, c) = (rng.below(4), rng.below(256), rng.below(256));
        let method = METHODS[rng.below(4)];
        let path = PATHS[rng.below(6)];
        let status = STATUSES[rng.below(6)];
        writeln!(
            out,
            "10.{a}.{b}.{c} - [{:02}:{:02}:{:02}] \"{method} {path} HTTP/1.1\" {status} {} {}ms",
            i / 3600 % 24,
            i / 60 % 60,
            i % 60,
            rng.below(90000),
            rng.below(3000)
        )
        .unwrap();
        if rng.below(20) == 0 {
            out.push_str("-- worker restarted --\n");
        }
    }
    out
}

fn digits(text: &[u8]) -> Option<i64> {
    let mut value = 0;
    for byte in text {
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value * 10 + (byte - b'0') as i64;
    }
    (!text.is_empty()).then_some(value)
}

struct Request<'a> {
    path: &'a [u8],
    status: i64,
    size: i64,
    time: i64,
}

fn parse(line: &[u8]) -> Option<Request<'_>> {
    let mut end = line.rsplitn(4, |&byte| byte == b' ');
    let time = digits(end.next()?.strip_suffix(b"ms")?)?;
    let size = digits(end.next()?)?;
    let status = digits(end.next()?).filter(|status| (100..1000).contains(status))?;
    let mut start = end.next()?.strip_suffix(b"\"")?.split(|&byte| byte == b' ');
    let (_address, dash, clock) = (start.next()?, start.next()?, start.next()?);
    let _method = start.next()?.strip_prefix(b"\"")?;
    let path = start.next()?;
    start.next()?;
    let framed = clock.starts_with(b"[") && clock.ends_with(b"]");
    (dash == b"-" && framed).then_some(Request {
        path,
        status,
        size,
        time,
    })
}

fn main() {
    let lines: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 149 };
    let log = make_log(lines, &mut rng);
    let mut matched = 0;
    let mut failed: HashMap<&[u8], i64> = HashMap::new();
    let mut slow = 0;
    let mut bytes = 0;
    let mut rest = log.as_bytes();
    while let Some(end) = memchr::memchr(b'\n', rest) {
        let line = &rest[..end];
        rest = &rest[end + 1..];
        let Some(request) = parse(line) else { continue };
        matched += 1;
        bytes += request.size;
        slow += (request.time > 2500) as i64;
        if request.status / 100 == 5 {
            *failed.entry(request.path).or_insert(0) += 1;
        }
    }
    let (path, count) = failed
        .iter()
        .min_by_key(|(path, count)| (-**count, **path))
        .unwrap();
    println!(
        "log_scan lines={lines} matched={matched} bytes={bytes} slow={slow} worst={}:{count}",
        String::from_utf8_lossy(path)
    );
}

// Parses a buffer of pipelined HTTP/1.x requests.
// Names and values are borrowed from the input. Only text with an escape or a
// plus is copied, into a buffer used again for each request.
use memchr::{memchr, memchr2, memchr3};

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

#[derive(Clone, Copy)]
enum Method {
    Get,
    Post,
    Put,
    Delete,
}

type Failure = &'static str;

const CUT_SHORT: Failure = "the request is cut short";
const BAD_ESCAPE: Failure = "bad percent escape";
const NOT_UTF8: Failure = "text is not UTF-8";

struct Header<'a> {
    /// As written. HTTP compares names without case.
    name: &'a str,
    value: &'a str,
}

/// Text that is part of the input, or a range of the decoded buffer.
enum Text<'a> {
    Borrowed(&'a str),
    Decoded(usize, usize),
}

impl Text<'_> {
    fn len(&self) -> usize {
        match self {
            Text::Borrowed(text) => text.len(),
            Text::Decoded(start, end) => end - start,
        }
    }
}

struct Request<'a> {
    method: Method,
    path: Text<'a>,
    minor: u8,
    body: usize,
    next: usize,
    close: bool,
}

/// Lists that keep their space from one request to the next.
#[derive(Default)]
struct Lists<'a> {
    query: Vec<(Text<'a>, Text<'a>)>,
    headers: Vec<Header<'a>>,
    decoded: Vec<u8>,
}

fn build(rng: &mut Rng, count: usize) -> Vec<u8> {
    let methods = ["GET", "GET", "POST", "PUT", "DELETE"];
    let paths = [
        "/v1/chat%20rooms",
        "/",
        "/static/app.js",
        "/users/42/orders",
        "/caf%C3%A9/menu",
    ];
    let names = [
        "Accept",
        "User-Agent",
        "X-Request-Id",
        "Cookie",
        "Accept-Encoding",
        "Referer",
        "X-Trace",
    ];
    let mut out = Vec::new();
    for i in 0..count {
        let method = methods[rng.next() as usize % 5];
        let mut text = format!("{method} {}", paths[rng.next() as usize % 5]);
        for p in 0..rng.next() % 4 {
            text += if p == 0 { "?" } else { "&" };
            text += &format!("key{p}=value+{}%21", rng.next() % 1000);
        }
        let minor = if rng.next() % 8 > 0 { 1 } else { 0 };
        text += &format!(" HTTP/1.{minor}\r\nHost: example{}.com\r\n", i % 7);
        for h in 0..3 + rng.next() as usize % 5 {
            text += &format!("{}: item-{}; level={h}\r\n", names[h], rng.next());
        }
        if rng.next() % 5 == 0 {
            text += "CONNECTION: Close\r\n";
        }
        let mut body = 0;
        if method == "POST" || method == "PUT" {
            body = rng.next() % 200;
            text += &format!("Content-Length: {body}\r\n");
        }
        text += "\r\n";
        out.extend_from_slice(text.as_bytes());
        for b in 0..body {
            out.push(b'a' + (b % 26) as u8);
        }
    }
    out
}

fn find(data: &[u8], start: usize, wanted: u8) -> Result<usize, Failure> {
    let rest = data.get(start..).ok_or(CUT_SHORT)?;
    memchr(wanted, rest)
        .map(|offset| start + offset)
        .ok_or(CUT_SHORT)
}

fn text(data: &[u8]) -> Result<&str, Failure> {
    std::str::from_utf8(data).map_err(|_| NOT_UTF8)
}

fn hex_value(c: u8) -> Result<u8, Failure> {
    match c {
        b'0'..=b'9' => Ok(c - b'0'),
        b'A'..=b'F' => Ok(c - b'A' + 10),
        b'a'..=b'f' => Ok(c - b'a' + 10),
        _ => Err(BAD_ESCAPE),
    }
}

fn decode<'a>(data: &'a [u8], decoded: &mut Vec<u8>) -> Result<Text<'a>, Failure> {
    let Some(first) = memchr2(b'%', b'+', data) else {
        return Ok(Text::Borrowed(text(data)?));
    };
    let start = decoded.len();
    decoded.extend_from_slice(&data[..first]);
    let mut i = first;
    while i < data.len() {
        let c = data[i];
        if c == b'%' {
            if i + 2 >= data.len() {
                return Err(BAD_ESCAPE);
            }
            decoded.push(hex_value(data[i + 1])? * 16 + hex_value(data[i + 2])?);
            i += 3;
        } else {
            decoded.push(if c == b'+' { b' ' } else { c });
            i += 1;
        }
    }
    text(&decoded[start..])?;
    Ok(Text::Decoded(start, decoded.len()))
}

fn parse_method(name: &[u8]) -> Result<Method, Failure> {
    match name {
        b"GET" => Ok(Method::Get),
        b"POST" => Ok(Method::Post),
        b"PUT" => Ok(Method::Put),
        b"DELETE" => Ok(Method::Delete),
        _ => Err("unknown method"),
    }
}

fn parse_query<'a>(data: &'a [u8], lists: &mut Lists<'a>) -> Result<(), Failure> {
    let mut rest = data;
    while !rest.is_empty() {
        let stop = memchr(b'&', rest).unwrap_or(rest.len());
        let pair = &rest[..stop];
        let equals = memchr(b'=', pair).unwrap_or(stop);
        let key = decode(&pair[..equals], &mut lists.decoded)?;
        let value = decode(&pair[stop.min(equals + 1)..], &mut lists.decoded)?;
        lists.query.push((key, value));
        rest = &rest[rest.len().min(stop + 1)..];
    }
    Ok(())
}

fn parse_request<'a>(
    data: &'a [u8],
    start: usize,
    lists: &mut Lists<'a>,
) -> Result<Request<'a>, Failure> {
    lists.query.clear();
    lists.headers.clear();
    lists.decoded.clear();
    let space = find(data, start, b' ')?;
    let method = parse_method(&data[start..space])?;
    let target = space + 1;
    let stop = target + memchr2(b' ', b'?', &data[target..]).ok_or(CUT_SHORT)?;
    let path = decode(&data[target..stop], &mut lists.decoded)?;
    let mut target_end = stop;
    if data[stop] == b'?' {
        target_end = find(data, stop + 1, b' ')?;
        parse_query(&data[stop + 1..target_end], lists)?;
    }
    let line_end = find(data, target_end, b'\r')?;
    let minor = data[line_end - 1] - b'0';

    let mut close = minor != 1;
    let mut connection = false;
    let mut length = None;
    let mut i = line_end + 2;
    let next = loop {
        // A header's colon comes before the end of its line.
        let rest = data.get(i..).ok_or(CUT_SHORT)?;
        let colon = i + memchr3(b':', b'\r', b'\r', rest).ok_or(CUT_SHORT)?;
        if data[colon] == b'\r' {
            if colon == i {
                break colon + 2;
            }
            return Err("header without a colon");
        }
        let end = find(data, colon, b'\r')?;
        let mut from = colon + 1;
        while from < end && data[from] == b' ' {
            from += 1;
        }
        let header = Header {
            name: text(&data[i..colon])?,
            value: text(&data[from..end])?,
        };
        if header.name.len() == 10 && !connection && header.name.eq_ignore_ascii_case("connection")
        {
            connection = true;
            close = header.value.eq_ignore_ascii_case("close");
        }
        if header.name.len() == 14
            && length.is_none()
            && header.name.eq_ignore_ascii_case("content-length")
        {
            length = Some(header.value);
        }
        lists.headers.push(header);
        i = end + 2;
    };
    let body = match length {
        Some(length) => length.parse().map_err(|_| "bad content length")?,
        None => 0,
    };
    Ok(Request {
        method,
        path,
        minor,
        body,
        next: next + body,
        close,
    })
}

#[derive(Default)]
struct Summary {
    requests: i64,
    headers: usize,
    pairs: usize,
    body: usize,
    closes: i64,
    check: usize,
}

fn parse_all<'a>(
    data: &'a [u8],
    lists: &mut Lists<'a>,
    summary: &mut Summary,
) -> Result<(), Failure> {
    let mut position = 0;
    while position < data.len() {
        let request = parse_request(data, position, lists)?;
        debug_assert!(request.minor <= 1);
        summary.requests += 1;
        summary.headers += lists.headers.len();
        summary.pairs += lists.query.len();
        summary.body += request.body;
        summary.closes += request.close as i64;
        let weight = match request.method {
            Method::Get => 1,
            Method::Post => 2,
            Method::Put => 3,
            Method::Delete => 4,
        };
        let mut length = request.path.len() * weight;
        for (key, value) in &lists.query {
            length += key.len() + value.len();
        }
        for header in &lists.headers {
            length += header.name.len() * header.value.len();
        }
        summary.check = (summary.check * 31 + length) % 1000000007;
        position = request.next;
    }
    Ok(())
}

fn main() {
    let rounds: i64 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(0);
    let mut rng = Rng { state: 61 };
    let data = build(&mut rng, 500);
    let mut summary = Summary::default();
    let mut lists = Lists::default();
    for _ in 0..rounds {
        if let Err(message) = parse_all(&data, &mut lists, &mut summary) {
            println!("{message}");
            return;
        }
    }
    println!(
        "http_request_head_parser rounds={rounds} requests={} headers={} pairs={} body={} closes={} check={}",
        summary.requests, summary.headers, summary.pairs, summary.body, summary.closes, summary.check
    );
}

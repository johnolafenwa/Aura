// Parses a buffer of pipelined HTTP/1.x requests.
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

struct Header {
    name: String,
    value: String,
}

struct Request {
    method: Method,
    path: String,
    query: Vec<(String, String)>,
    minor: i64,
    headers: Vec<Header>,
    body: usize,
    next: usize,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|header| header.name == name)
            .map(|header| header.value.as_str())
    }

    fn keep_alive(&self) -> bool {
        match self.header("connection") {
            None => self.minor == 1,
            Some(connection) => connection.to_lowercase() != "close",
        }
    }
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

fn to_text(data: Vec<u8>) -> Result<String, String> {
    String::from_utf8(data).map_err(|_| "text is not UTF-8".to_string())
}

fn find(data: &[u8], start: usize, wanted: u8) -> Result<usize, String> {
    match data[start..].iter().position(|&c| c == wanted) {
        Some(offset) => Ok(start + offset),
        None => Err("the request is cut short".to_string()),
    }
}

fn hex_value(c: u8) -> Result<u8, String> {
    match c {
        b'0'..=b'9' => Ok(c - 48),
        b'A'..=b'F' => Ok(c - 55),
        b'a'..=b'f' => Ok(c - 87),
        _ => Err("bad percent escape".to_string()),
    }
}

fn decode(data: &[u8]) -> Result<String, String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let c = data[i];
        if c == b'%' {
            if i + 2 >= data.len() {
                return Err("bad percent escape".to_string());
            }
            out.push(hex_value(data[i + 1])? * 16 + hex_value(data[i + 2])?);
            i += 3;
        } else {
            out.push(if c == b'+' { b' ' } else { c });
            i += 1;
        }
    }
    to_text(out)
}

fn parse_method(name: &str) -> Result<Method, String> {
    match name {
        "GET" => Ok(Method::Get),
        "POST" => Ok(Method::Post),
        "PUT" => Ok(Method::Put),
        "DELETE" => Ok(Method::Delete),
        _ => Err(format!("unknown method {name}")),
    }
}

fn parse_query(data: &[u8], start: usize, end: usize) -> Result<Vec<(String, String)>, String> {
    let mut pairs = Vec::new();
    let mut i = start;
    while i < end {
        let mut stop = i;
        let mut equals = None;
        while stop < end && data[stop] != b'&' {
            if data[stop] == b'=' && equals.is_none() {
                equals = Some(stop);
            }
            stop += 1;
        }
        let equals = equals.unwrap_or(stop);
        pairs.push((
            decode(&data[i..equals])?,
            decode(&data[stop.min(equals + 1)..stop])?,
        ));
        i = stop + 1;
    }
    Ok(pairs)
}

fn parse_headers(data: &[u8], start: usize) -> Result<(Vec<Header>, usize), String> {
    let mut headers = Vec::new();
    let mut i = start;
    loop {
        let end = find(data, i, b'\r')?;
        if end == i {
            return Ok((headers, end + 2));
        }
        let colon = find(data, i, b':')?;
        if colon > end {
            return Err("header without a colon".to_string());
        }
        let name = data[i..colon]
            .iter()
            .map(|c| c.to_ascii_lowercase())
            .collect();
        let mut from = colon + 1;
        while from < end && data[from] == b' ' {
            from += 1;
        }
        headers.push(Header {
            name: to_text(name)?,
            value: to_text(data[from..end].to_vec())?,
        });
        i = end + 2;
    }
}

fn parse_request(data: &[u8], start: usize) -> Result<Request, String> {
    let space = find(data, start, b' ')?;
    let method = parse_method(&to_text(data[start..space].to_vec())?)?;
    let target = space + 1;
    let target_end = find(data, target, b' ')?;
    let mut path_end = target;
    while path_end < target_end && data[path_end] != b'?' {
        path_end += 1;
    }
    let path = decode(&data[target..path_end])?;
    let query = parse_query(data, path_end + 1, target_end)?;
    let line_end = find(data, target_end, b'\r')?;
    let minor = (data[line_end - 1] - b'0') as i64;
    let (headers, body_start) = parse_headers(data, line_end + 2)?;
    let mut request = Request {
        method,
        path,
        query,
        minor,
        headers,
        body: 0,
        next: body_start,
    };
    if let Some(length) = request.header("content-length") {
        let body = length
            .parse()
            .map_err(|_| "bad content length".to_string())?;
        request.body = body;
        request.next = body_start + body;
    }
    Ok(request)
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

fn parse_all(data: &[u8], summary: &mut Summary) -> Result<(), String> {
    let mut position = 0;
    while position < data.len() {
        let request = parse_request(data, position)?;
        summary.requests += 1;
        summary.headers += request.headers.len();
        summary.pairs += request.query.len();
        summary.body += request.body;
        if !request.keep_alive() {
            summary.closes += 1;
        }
        let weight = match request.method {
            Method::Get => 1,
            Method::Post => 2,
            Method::Put => 3,
            Method::Delete => 4,
        };
        let mut length = request.path.len() * weight;
        for (key, value) in &request.query {
            length += key.len() + value.len();
        }
        for header in &request.headers {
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
    for _ in 0..rounds {
        if let Err(message) = parse_all(&data, &mut summary) {
            println!("{message}");
            return;
        }
    }
    println!(
        "http_request_head_parser rounds={rounds} requests={} headers={} pairs={} body={} closes={} check={}",
        summary.requests, summary.headers, summary.pairs, summary.body, summary.closes, summary.check
    );
}

//! Strictly sequential HTTP/1.1 messages. There is only one live desk,
//! owned by the server thread. A second instance verifies the journal.
use super::*;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}
struct Request<'a> {
    method: &'a str,
    path: &'a str,
    cookie: &'a str,
    form: &'a str,
}
impl<'a> Request<'a> {
    fn parse(line: &'a str) -> io::Result<Self> {
        let mut fields = line.split(' ');
        let [Some(method), Some(path), Some(cookie), Some(form), None] =
            std::array::from_fn(|_| fields.next())
        else {
            return Err(invalid("malformed request"));
        };
        if [method, path, cookie, form]
            .iter()
            .any(|field| field.is_empty())
        {
            return Err(invalid("missing request field"));
        }
        Ok(Self {
            method,
            path,
            cookie,
            form,
        })
    }
    fn process(&self, desk: &mut Desk) -> (u16, String) {
        match desk.request(self.method, self.path, self.cookie, self.form) {
            Ok(body) => (200, body),
            Err((status, body)) => (status, body.into()),
        }
    }
    fn wire(&self) -> String {
        let mut out = format!("{} {}", self.method, self.path);
        let fields = if self.form == "-" { "" } else { self.form };
        let body = if self.method == "GET" {
            if !fields.is_empty() {
                out.push('?');
                out.push_str(fields)
            }
            ""
        } else {
            fields
        };
        out.push_str(" HTTP/1.1\r\nHost: localhost\r\n");
        if self.cookie != "-" {
            out.push_str(&format!("Cookie: sid={}\r\n", self.cookie))
        }
        out.push_str(&format!(
            "Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        ));
        out
    }
}
fn recover(path: &Path) -> io::Result<(Desk, usize)> {
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    let mut data = Vec::new();
    file.read_to_end(&mut data)?;
    let complete = data.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
    if complete < data.len() {
        file.set_len(complete as u64)?;
    }
    let text =
        std::str::from_utf8(&data[..complete]).map_err(|_| invalid("bad journal encoding"))?;
    let mut desk = Desk::new();
    let mut count = 0;
    for event in text.split_terminator('\n') {
        let (line, reply) = event
            .split_once('\t')
            .ok_or_else(|| invalid("invalid event"))?;
        let request = Request::parse(line)?;
        let (status, body) = request.process(&mut desk);
        if request.method != "POST" || status != 200 || format!("{status} {body}") != reply {
            return Err(invalid("journal mismatch"));
        }
        count += 1;
    }
    Ok((desk, count))
}
struct Message {
    start: String,
    cookie: String,
    body: String,
}
async fn read_message(stream: &mut BufReader<TcpStream>) -> io::Result<Option<Message>> {
    let mut start = String::new();
    if stream.read_line(&mut start).await? == 0 {
        return Ok(None);
    }
    let mut cookie = "-".to_string();
    let mut length = None;
    let mut line = String::new();
    loop {
        line.clear();
        if stream.read_line(&mut line).await? == 0 {
            return Err(invalid("truncated headers"));
        }
        if line == "\r\n" {
            break;
        }
        if let Some(len) = line.trim_end().strip_prefix("Content-Length: ") {
            length = len.parse::<usize>().ok()
        }
        if let Some(id) = line.trim_end().strip_prefix("Cookie: sid=") {
            cookie = id.into()
        }
    }
    let mut data = vec![0; length.ok_or_else(|| invalid("bad length"))?];
    stream.read_exact(&mut data).await?;
    let body = String::from_utf8(data).map_err(|_| invalid("bad body"))?;
    Ok(Some(Message {
        start,
        cookie,
        body,
    }))
}
fn response(status: u16, body: &str) -> String {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        422 => "Unprocessable Content",
        _ => "Internal Server Error",
    };
    format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{}",
        body.len(),
        body
    )
}
async fn serve(listener: TcpListener, path: PathBuf) -> io::Result<usize> {
    let (socket, _) = listener.accept().await?;
    socket.set_nodelay(true)?;
    let mut stream = BufReader::new(socket);
    let (mut desk, _) = recover(&path)?;
    let mut file = File::options().append(true).open(&path)?;
    while let Some(msg) = read_message(&mut stream).await? {
        let mut words = msg.start.split_whitespace();
        let method = words.next().ok_or_else(|| invalid("no method"))?;
        let target = words.next().ok_or_else(|| invalid("no path"))?;
        let (path, fields) = target.split_once('?').unwrap_or((target, &msg.body));
        let form = if fields.is_empty() { "-" } else { fields };
        let cookie = msg.cookie.as_str();
        let request = Request {
            method,
            path,
            cookie,
            form,
        };
        let (status, body) = request.process(&mut desk);
        if method == "POST" && status == 200 {
            let entry = format!("{method} {path} {cookie} {form}\t{status} {body}\n");
            file.write_all(entry.as_bytes())?;
            file.flush()?;
        }
        stream
            .get_mut()
            .write_all(response(status, &body).as_bytes())
            .await?;
    }
    drop(file);
    let (replayed, count) = recover(&path)?;
    if replayed != desk {
        return Err(invalid("recovered records disagree"));
    }
    Ok(count)
}
#[derive(Default)]
struct Stats {
    samples: Vec<u128>,
    statuses: u64,
    bytes: usize,
    checksum: u64,
}
impl Stats {
    fn observe(&mut self, elapsed: u128, status: u16, line: &str, body_length: usize) {
        self.samples.push(elapsed);
        self.statuses += status as u64;
        self.bytes += body_length;
        for b in line.bytes() {
            self.checksum = (self.checksum * 131 + b as u64) % 1_000_000_007;
        }
    }
    fn report(&mut self, events: usize, benchmark: bool) {
        self.samples.sort_unstable();
        let n = self.samples.len();
        if n > 0 {
            eprintln!(
                "latency_us p50={} p99={} max={}",
                self.samples[n / 2],
                self.samples[n * 99 / 100],
                self.samples[n - 1]
            );
        }
        if benchmark {
            println!(
                "session_service requests={n} statuses={} bytes={} events={events} checksum={}",
                self.statuses, self.bytes, self.checksum
            );
        }
    }
}
struct Client {
    socket: BufReader<TcpStream>,
    stats: Stats,
    echo: bool,
}
impl Client {
    async fn send(&mut self, line: &str) -> io::Result<()> {
        let wire = Request::parse(line)?.wire();
        let start = Instant::now();
        self.socket.get_mut().write_all(wire.as_bytes()).await?;
        let reply = read_message(&mut self.socket)
            .await?
            .ok_or_else(|| invalid("server disconnected"))?;
        let elapsed = start.elapsed().as_micros();
        let status = reply
            .start
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| invalid("missing status"))?;
        let answer = format!("{status} {}\n", reply.body);
        if self.echo {
            print!("{answer}")
        }
        self.stats
            .observe(elapsed, status, &answer, reply.body.len());
        Ok(())
    }
    async fn benchmark(&mut self, rounds: u64) -> io::Result<()> {
        for id in 1..=3 {
            self.send(&format!("POST /login - user={id}")).await?
        }
        self.send("POST /promo/add 1 code=bulk&percent=20&days=5&uses=1000000")
            .await?;
        let mut seed = 73u64;
        for i in 1..=rounds {
            seed = seed * 48271 % 2147483647;
            let u = 2 + seed % 2;
            let rate = 10 + seed % 91;
            let q = 1 + seed % 3;
            let d = 1 + seed % 7;
            let terms = format!("user={u}&item={i}&depot=1&qty={q}&days={d}&promo={}", i % 2);
            self.send(&format!("POST /credit 1 user={u}&amount=5000"))
                .await?;
            self.send(&format!(
                "POST /item/add 1 name=tool{i}&rate={rate}&bond=40"
            ))
            .await?;
            self.send(&format!("POST /stock/add 1 item={i}&depot=1&qty=10"))
                .await?;
            self.send(&format!("GET /quote {u} {terms}")).await?;
            self.send(&format!("POST /book {u} {terms}")).await?;
            self.send(&format!("GET /rental {u} rental={i}")).await?;
            self.send(&format!("POST /collect 1 rental={i}&rev=1"))
                .await?;
            self.send(&format!("POST /cancel {u} rental={i}&rev=2"))
                .await?;
            self.send(&format!("POST /extend {u} rental={i}&rev=2&days=1"))
                .await?;
            self.send(&format!("POST /return 1 rental={i}&rev=3&damaged=1&lost=0"))
                .await?;
            self.send(&format!("POST /repair/fix 1 ticket={i}&rev=1"))
                .await?;
            self.send(&format!("POST /transfer 1 item={i}&depot=1&to=2&qty=2"))
                .await?;
            self.send(&format!("POST /receive 1 transfer={i}")).await?;
            self.send(&format!("POST /review {u} rental={i}&score={d}&note=good"))
                .await?;
            self.send(&format!("GET /stock {u} item={i}")).await?;
            self.send(&format!("GET /receipt {u} rental={i}")).await?;
        }
        for request in [
            "GET /audit 1 -",
            "GET /inventory 1 -",
            "GET /sales 1 from=0&until=1",
            "GET /user 2 user=2",
            "GET /user 3 user=3",
            "POST /logout 2 -",
            "GET /me 2 -",
        ] {
            self.send(request).await?
        }
        Ok(())
    }
}
pub async fn run() -> io::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let (rounds, script, dir) = match args.as_slice() {
        [mode, file, dir] if mode == "script" => (0, fs::read_to_string(file)?, dir),
        [n, dir] => {
            let size = n
                .parse::<u64>()
                .ok()
                .filter(|n| (1..=100000).contains(n))
                .ok_or_else(|| invalid("invalid size"))?;
            (size, String::new(), dir)
        }
        _ => return Err(invalid("usage: session_service N DIR | script FILE DIR")),
    };
    let path = Path::new(dir).join("events.log");
    if rounds != 0 {
        File::create(&path)?;
    }
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let address = listener.local_addr()?;
    let worker = tokio::spawn(serve(listener, path));
    let socket = TcpStream::connect(address).await?;
    socket.set_nodelay(true)?;
    let mut client = Client {
        socket: BufReader::new(socket),
        stats: Stats::default(),
        echo: rounds == 0,
    };
    let result = if rounds != 0 {
        client.benchmark(rounds).await
    } else {
        let lines = script.lines();
        let mut sent = Ok(());
        for line in lines.filter(|line| !line.is_empty() && !line.starts_with('#')) {
            sent = client.send(line).await;
            if sent.is_err() {
                break;
            }
        }
        sent
    };
    drop(client.socket);
    let events = worker.await.map_err(|_| invalid("service failed"))??;
    result?;
    client.stats.report(events, rounds != 0);
    Ok(())
}

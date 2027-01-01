//! A server that streams answers word by word as server-sent events, with many
//! clients that each ask, read the events as they come, and ask again.
//!
//! Buffers are reused, both sides take whole reads and look for line ends in them, and
//! the parts of an event that do not change are copied.
use memchr::memchr;
use std::io::Write;
use std::time::Instant;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const WORDS: [&str; 16] = [
    "the",
    "model",
    "writes",
    "one",
    "word",
    "after",
    "another",
    "and",
    "sends",
    "each",
    "at",
    "once",
    r#"\"quoted\""#,
    "text",
    "too",
    "naïve",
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

/// Bytes that were read but not used yet.
struct Reader {
    buffer: Vec<u8>,
    start: usize,
    end: usize,
}

impl Reader {
    fn new() -> Reader {
        Reader {
            buffer: vec![0; 16384],
            start: 0,
            end: 0,
        }
    }

    /// The next whole line without its line end, if it has arrived.
    fn line(&mut self) -> Option<&[u8]> {
        let bytes = &self.buffer[self.start..self.end];
        let length = memchr(b'\n', bytes)?;
        self.start += length + 1;
        let line = &bytes[..length];
        Some(line.strip_suffix(b"\r").unwrap_or(line))
    }

    /// Waits for more bytes. False means that the other side is gone.
    async fn fill(&mut self, stream: &mut TcpStream) -> std::io::Result<bool> {
        self.buffer.copy_within(self.start..self.end, 0);
        self.end -= self.start;
        self.start = 0;
        let count = stream.read(&mut self.buffer[self.end..]).await?;
        self.end += count;
        Ok(count > 0)
    }
}

fn parse_query(line: &[u8]) -> (u64, usize) {
    let line = std::str::from_utf8(line).unwrap();
    let number = |name: &str| {
        let rest = &line[line.find(name).unwrap() + name.len()..];
        let end = rest.find(|c: char| !c.is_ascii_digit());
        &rest[..end.unwrap_or(rest.len())]
    };
    let seed = number("seed=").parse().unwrap();
    (seed, number("tokens=").parse().unwrap())
}

async fn serve(mut stream: TcpStream) -> std::io::Result<()> {
    stream.set_nodelay(true)?;
    let mut reader = Reader::new();
    let mut query = (1, 0);
    let mut out = Vec::with_capacity(256);
    loop {
        let Some(line) = reader.line() else {
            if !reader.fill(&mut stream).await? {
                return Ok(());
            }
            continue;
        };
        if line.starts_with(b"GET ") {
            query = parse_query(line);
        }
        if !line.is_empty() {
            continue;
        }
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n")
            .await?;
        let mut rng = Rng { state: query.0 };
        for index in 0..query.1 {
            let word = WORDS[rng.next() as usize % 16];
            out.clear();
            out.extend_from_slice(b"data: {\"index\":");
            out.extend_from_slice(itoa::Buffer::new().format(index).as_bytes());
            out.extend_from_slice(b",\"text\":\"");
            out.extend_from_slice(word.as_bytes());
            out.extend_from_slice(b" \"}\n\n");
            stream.write_all(&out).await?;
        }
        stream.write_all(b"data: [DONE]\n\n").await?;
    }
}

#[derive(Default)]
struct Received {
    events: usize,
    bytes: usize,
    checksum: u64,
    waits: Vec<u64>,
}

async fn ask(
    address: std::net::SocketAddr,
    client: usize,
    requests: usize,
) -> std::io::Result<Received> {
    let mut received = Received::default();
    received.waits.reserve(requests);
    let mut rng = Rng {
        state: 6901 + client as u64,
    };
    let mut stream = TcpStream::connect(address).await?;
    stream.set_nodelay(true)?;
    let mut reader = Reader::new();
    let mut request = Vec::with_capacity(128);
    for _ in 0..requests {
        let seed = rng.next();
        let tokens = 20 + rng.next() % 60;
        request.clear();
        write!(
            request,
            "GET /generate?seed={seed}&tokens={tokens} HTTP/1.1\r\nHost: {address}\r\n\r\n"
        )?;
        let started = Instant::now();
        stream.write_all(&request).await?;
        let mut first = true;
        loop {
            let Some(line) = reader.line() else {
                assert!(reader.fill(&mut stream).await?, "the server closed early");
                continue;
            };
            let Some(data) = line.strip_prefix(b"data: ") else {
                continue;
            };
            if data == b"[DONE]" {
                break;
            }
            if first {
                received.waits.push(started.elapsed().as_micros() as u64);
                first = false;
            }
            let name = b"\"text\":\"";
            let at = memchr(b',', data).unwrap() + 1;
            let text = &data[at + name.len()..data.len() - 2];
            received.events += 1;
            received.bytes += text.len();
            for byte in text {
                received.checksum = (received.checksum * 31 + *byte as u64) % 1000000007;
            }
        }
    }
    Ok(received)
}

/// Prints the middle, 99th and worst wait for a first word to standard error.
fn print_latency(mut times: Vec<u64>) {
    times.sort_unstable();
    let n = times.len();
    eprintln!(
        "latency_us p50={} p99={} max={}",
        times[n / 2],
        times[n * 99 / 100],
        times[n - 1]
    );
}

async fn run(clients: usize, requests: usize) -> std::io::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            tokio::spawn(serve(stream));
        }
    });
    let tasks: Vec<_> = (0..clients)
        .map(|client| tokio::spawn(ask(address, client, requests)))
        .collect();
    let mut total = Received::default();
    for task in tasks {
        let part = task.await.unwrap()?;
        total.events += part.events;
        total.bytes += part.bytes;
        total.checksum = (total.checksum * 31 + part.checksum) % 1000000007;
        total.waits.extend(part.waits);
    }
    print_latency(total.waits);
    println!(
        "sse_stream clients={clients} requests={} events={} bytes={} checksum={}",
        clients * requests,
        total.events,
        total.bytes,
        total.checksum
    );
    Ok(())
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let clients = std::env::args().nth(1).unwrap().parse().unwrap();
    let requests = std::env::args().nth(2).unwrap().parse().unwrap();
    tokio::spawn(run(clients, requests)).await.unwrap()
}

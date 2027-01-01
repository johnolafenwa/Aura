//! A server that streams answers word by word as server-sent events, with many
//! clients that each ask, read the events as they come, and ask again.
use std::time::Instant;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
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
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Query {
    seed: i64,
    tokens: i64,
}

type Lines = tokio::io::Lines<BufReader<OwnedReadHalf>>;

/// Reads one request with its headers. The answer is None when the client is gone.
async fn read_request(lines: &mut Lines) -> std::io::Result<Option<Query>> {
    let mut query = None;
    while let Some(line) = lines.next_line().await? {
        if line.is_empty() {
            return Ok(query);
        }
        if line.starts_with("GET ") {
            query = Some(parse_query(&line));
        }
    }
    Ok(None)
}

/// Takes the numbers out of "GET /generate?seed=1&tokens=2 HTTP/1.1".
fn parse_query(line: &str) -> Query {
    let mut query = Query { seed: 1, tokens: 0 };
    let target = line.split(' ').nth(1).unwrap_or_default();
    if let Some((_, rest)) = target.split_once('?') {
        for pair in rest.split('&') {
            match pair.split_once('=') {
                Some(("seed", value)) => query.seed = value.parse().unwrap(),
                Some(("tokens", value)) => query.tokens = value.parse().unwrap(),
                _ => {}
            }
        }
    }
    query
}

async fn serve(stream: TcpStream) -> std::io::Result<()> {
    // Small writes must not wait for each other.
    stream.set_nodelay(true)?;
    let (read, mut write) = stream.into_split();
    let mut lines = BufReader::new(read).lines();
    while let Some(query) = read_request(&mut lines).await? {
        answer(&mut write, &query).await?;
    }
    Ok(())
}

/// Sends one event for each word as soon as it is there.
async fn answer(write: &mut OwnedWriteHalf, query: &Query) -> std::io::Result<()> {
    write
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n")
        .await?;
    let mut rng = Rng { state: query.seed };
    for index in 0..query.tokens {
        let word = WORDS[rng.next() as usize % 16];
        let event = format!("data: {{\"index\":{index},\"text\":\"{word} \"}}\n\n");
        write.write_all(event.as_bytes()).await?;
    }
    write.write_all(b"data: [DONE]\n\n").await
}

#[derive(Default)]
struct Received {
    events: usize,
    bytes: usize,
    checksum: u64,
    /// How long each first word took, in microseconds.
    waits: Vec<u64>,
}

async fn ask(address: String, client: usize, requests: usize) -> std::io::Result<Received> {
    let mut received = Received::default();
    let mut rng = Rng {
        state: 6901 + client as i64,
    };
    let stream = TcpStream::connect(&address).await?;
    stream.set_nodelay(true)?;
    let (read, mut write) = stream.into_split();
    let mut lines = BufReader::new(read).lines();
    for _ in 0..requests {
        let seed = rng.next();
        let tokens = 20 + rng.next() % 60;
        let request = format!(
            "GET /generate?seed={seed}&tokens={tokens} HTTP/1.1\r\nHost: {address}\r\n\r\n"
        );
        let started = Instant::now();
        write.write_all(request.as_bytes()).await?;
        let mut first = true;
        loop {
            let line = lines.next_line().await?.expect("the server closed early");
            if line == "data: [DONE]" {
                break;
            }
            if line.starts_with("data: ") {
                if first {
                    received.waits.push(started.elapsed().as_micros() as u64);
                    first = false;
                }
                received.note(&line);
            }
        }
    }
    Ok(received)
}

impl Received {
    /// Adds the text of one event to the totals.
    fn note(&mut self, line: &str) {
        let text = line
            .split_once("\"text\":\"")
            .and_then(|(_, rest)| rest.strip_suffix("\"}"));
        if let Some(text) = text {
            self.events += 1;
            self.bytes += text.len();
            for byte in text.bytes() {
                self.checksum = (self.checksum * 31 + byte as u64) % 1000000007;
            }
        }
    }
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

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let clients: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let requests: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?.to_string();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            tokio::spawn(serve(stream));
        }
    });
    let tasks: Vec<_> = (0..clients)
        .map(|client| tokio::spawn(ask(address.clone(), client, requests)))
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

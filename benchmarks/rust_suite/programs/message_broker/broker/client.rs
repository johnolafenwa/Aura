use super::*;
use std::io::{self, Write};
use std::time::Instant;
use std::{env, fs};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn require(condition: bool) -> io::Result<()> {
    if !condition {
        return Err(invalid("invalid reply"));
    }
    Ok(())
}

fn script(path: &str) -> io::Result<()> {
    let mut broker = Broker::default();
    let mut stdout = io::BufWriter::new(io::stdout().lock());
    for command in fs::read_to_string(path)?.lines().map(str::trim) {
        if command.is_empty() || command.starts_with(';') {
            continue;
        }
        writeln!(stdout, "{}", broker.command(command))?;
    }
    stdout.flush()
}

async fn serve(stream: TcpStream) -> io::Result<()> {
    let mut broker = Broker::default();
    let mut socket = BufReader::new(stream);
    let mut line = String::new();
    loop {
        line.clear();
        if socket.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        let mut reply = broker.command(line.trim());
        reply.push('\n');
        socket.get_mut().write_all(reply.as_bytes()).await?;
    }
}

struct Delivery {
    receipt: i64,
    id: i64,
    attempt: i64,
    topic: String,
    key: String,
    body: String,
}
impl Delivery {
    fn decode(row: &str) -> Answer<Self> {
        let parts: Vec<_> = row.split(':').collect();
        let [receipt, id, attempt, t, k, b] = parts.as_slice() else {
            return Err("delivery fields");
        };
        Ok(Self {
            receipt: positive(receipt)?,
            id: positive(id)?,
            attempt: positive(attempt)?,
            topic: topic(t, false)?.into(),
            key: name(k)?.into(),
            body: name(b)?.into(),
        })
    }
    fn validate(&self, expected: i64) -> io::Result<()> {
        require(
            self.receipt == expected
                && self.id > 0
                && self.attempt > 0
                && !self.topic.is_empty()
                && !self.key.is_empty()
                && !self.body.is_empty(),
        )
    }
}

enum Reply {
    Success,
    Data(Vec<Delivery>),
    Stats {
        accepted: i64,
        delivered: i64,
        acked: i64,
    },
}
fn integers<const N: usize>(parts: &[&str]) -> Answer<[i64; N]> {
    check(parts.len() == N, "field count")?;
    let mut values = [0; N];
    for (dst, src) in values.iter_mut().zip(parts) {
        *dst = number(src)?;
    }
    Ok(values)
}
fn decode(command: &str, line: &str) -> Answer<Reply> {
    if EXPERT {
        return fast::parse(line, |fields| decode_fields(command, fields));
    }
    let fields: Vec<_> = line.split_whitespace().collect();
    decode_fields(command, &fields)
}
fn decode_fields(command: &str, fields: &[&str]) -> Answer<Reply> {
    let op = command.split_whitespace().next().ok_or("command")?;
    match (op, fields) {
        ("QUEUE" | "FILTER" | "BIND" | "QUOTA" | "RULE" | "ACK" | "NACK" | "AUDIT", ["OK"]) => {}
        ("PUB", ["ERR", "denied" | "limited"]) => {}
        ("PUB", ["PUB", values @ ..]) => {
            let [id, _, _] = integers(values)?;
            check(id != 0, "publish")?;
        }
        ("PUB", ["DUP", values @ ..]) => {
            let [seq, id] = integers(values)?;
            check(seq != 0 && id != 0, "duplicate")?;
        }
        ("TICK", ["TIME", values @ ..]) | ("REPLAY", ["REPLAY", values @ ..]) => {
            integers::<3>(values)?;
        }
        ("REPORT", ["REPORT", values @ ..]) => {
            let [_, _, min, max, med, p99, _] = integers(values)?;
            check(min <= med && med <= p99 && p99 <= max, "percentiles")?;
        }
        ("GROUP", ["GROUP", rows]) => {
            if *rows != "-" {
                for row in rows.split(',') {
                    let (key, summary) = row.split_once(':').ok_or("group")?;
                    name(key)?;
                    integers::<3>(&summary.split(':').collect::<Vec<_>>())?;
                }
            }
        }
        ("DISCONNECT", ["RELEASED", n]) => {
            number(n)?;
        }
        ("INFO", ["INFO", queue, "paused" | "running", values @ ..]) => {
            check(command.split_whitespace().nth(1) == Some(*queue), "queue")?;
            let [cap, attempts, _, ready, waiting, leased, dead] = integers(values)?;
            check(
                cap >= ready + waiting + leased + dead && attempts > 0,
                "capacity",
            )?;
        }
        ("FETCH", ["DATA", rows]) => {
            let deliveries = if *rows == "-" {
                vec![]
            } else {
                rows.split(',')
                    .map(Delivery::decode)
                    .collect::<Answer<Vec<_>>>()?
            };
            return Ok(Reply::Data(deliveries));
        }
        ("STATS", ["STATS", values @ ..]) => {
            let [_, accepted, _, delivered, acked, _, _, _, _] = integers(values)?;
            check(acked <= delivered, "counts")?;
            return Ok(Reply::Stats {
                accepted,
                delivered,
                acked,
            });
        }
        _ => return Err("unexpected reply"),
    }
    Ok(Reply::Success)
}

struct Client {
    socket: BufReader<TcpStream>,
    durations: Vec<u128>,
    checksum: i64,
    deliveries: i64,
    request: String,
    response: String,
}
impl Client {
    async fn exchange(&mut self, command: &str) -> io::Result<Reply> {
        if EXPERT {
            self.request.clear();
            self.request.push_str(command);
            self.request.push('\n');
            self.response.clear();
            let start = Instant::now();
            self.socket
                .get_mut()
                .write_all(self.request.as_bytes())
                .await?;
            self.socket.read_line(&mut self.response).await?;
            self.durations.push(start.elapsed().as_micros());
            require(self.response.ends_with('\n'))?;
            // Apply four digest steps per reduction. The largest intermediate
            // is less than 131^4 * (1_000_000_007 + 2), within signed i64.
            let mut chunks = self.response.as_bytes().chunks_exact(4);
            for block in &mut chunks {
                let mut hash = self.checksum;
                for byte in block {
                    hash = hash * 131 + i64::from(*byte);
                }
                self.checksum = hash % 1_000_000_007;
            }
            for byte in chunks.remainder() {
                self.checksum = (self.checksum * 131 + i64::from(*byte)) % 1_000_000_007;
            }
            return decode(command, &self.response).map_err(invalid);
        }
        let request = format!("{command}\n");
        let mut reply = String::new();
        let start = Instant::now();
        self.socket.get_mut().write_all(request.as_bytes()).await?;
        self.socket.read_line(&mut reply).await?;
        self.durations.push(start.elapsed().as_micros());
        require(reply.ends_with('\n'))?;
        for b in reply.bytes() {
            self.checksum = (self.checksum * 131 + b as i64) % 1_000_000_007
        }
        decode(command, &reply).map_err(invalid)
    }
    async fn fetch(&mut self, q: &str, worker: &str, count: i64, duration: i64) -> io::Result<()> {
        let reply = self
            .exchange(&format!("FETCH {q} {worker} {count} {duration}"))
            .await?;
        let Reply::Data(rows) = reply else {
            return Err(invalid("expected DATA"));
        };
        for row in rows {
            self.deliveries += 1;
            row.validate(self.deliveries)?;
            let receipt = row.receipt;
            if receipt % 11 == 0 {
                continue;
            }
            let command = if receipt % 7 == 0 { "NACK" } else { "ACK" };
            self.exchange(&format!("{command} {q} {worker} {receipt}"))
                .await?;
        }
        Ok(())
    }
    async fn workload(&mut self, n: i64) -> io::Result<String> {
        for command in [
            "QUEUE work 96 3 1",
            "QUEUE alerts 64 2 2",
            "QUEUE archive 96 2 0",
            "FILTER urgent priority >= 6 OR body PREFIX red",
            "FILTER recent age < 6 AND NOT key = k0",
            "BIND work orders.# ALL",
            "BIND alerts orders.*.* urgent",
            "BIND archive orders.# recent",
            "QUOTA east 6 2",
            "RULE west DENY orders.r0.#",
        ] {
            self.exchange(command).await?;
        }
        let mut r = 97i64;
        for i in 0..n {
            r = r * 48271 % 2147483647;
            if i % 4 == 0 {
                self.exchange("TICK 1").await?;
            }
            let producer = if r % 2 == 0 { "east" } else { "west" };
            let color = if r % 7 == 0 { "red" } else { "blue" };
            let publish = format!(
                "PUB {producer} {} orders.r{}.s{} k{} {} {} {} {} {color}{}",
                i + 1,
                r / 2 % 6,
                r / 12 % 4,
                r / 48 % 8,
                r / 384 % 10,
                r / 3840 % 4,
                8 + r / 15360 % 20,
                i64::from(i % 5 == 0),
                r % 10000
            );
            self.exchange(&publish).await?;
            if i % 19 == 0 {
                self.exchange(&publish).await?;
            }
            if i % 2 == 0 {
                self.fetch("work", "alice", 2, 3).await?;
            }
            if i % 3 == 0 {
                self.fetch("alerts", "bob", 2, 4).await?;
            }
            if i % 4 == 0 {
                self.fetch("archive", "eve", 3, 2).await?;
            }
            if i % 31 == 0 {
                self.exchange("REPLAY work").await?;
            }
            if i % 47 == 0 {
                self.exchange("REPORT alerts ALL").await?;
            }
            if i % 59 == 0 {
                self.exchange("GROUP archive ALL key").await?;
            }
        }
        for command in [
            "TICK 3",
            "DISCONNECT alice",
            "INFO work",
            "INFO alerts",
            "INFO archive",
            "AUDIT",
        ] {
            self.exchange(command).await?;
        }
        let Reply::Stats {
            accepted,
            delivered,
            acked,
        } = self.exchange("STATS").await?
        else {
            return Err(invalid("stats"));
        };
        require(delivered == self.deliveries)?;
        let times = &mut self.durations;
        times.sort_unstable();
        let requests = times.len();
        eprintln!(
            "latency_us p50={} p99={} max={}",
            times[requests / 2],
            times[requests * 99 / 100],
            times[requests - 1]
        );
        Ok(format!("message_broker events={n} requests={requests} accepted={accepted} deliveries={delivered} acked={acked} checksum={}",self.checksum))
    }
}

async fn benchmark(n: i64) -> io::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let client = TcpStream::connect(listener.local_addr()?).await?;
    let (server, _) = listener.accept().await?;
    if EXPERT {
        server.set_nodelay(true)?;
        client.set_nodelay(true)?;
    }
    let worker = tokio::task::spawn_local(serve(server));
    let mut peer = Client {
        socket: BufReader::new(client),
        durations: Vec::new(),
        checksum: 0,
        deliveries: 0,
        request: String::new(),
        response: String::new(),
    };
    let result = peer.workload(n).await;
    peer.socket.get_mut().shutdown().await?;
    worker.await.map_err(|_| invalid("broker task failed"))??;
    println!("{}", result?);
    Ok(())
}

pub async fn run() -> io::Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    match args.as_slice() {
        [mode, file] if mode == "script" => script(file),
        [n] => benchmark(bounded(n, 1, 1_000_000).map_err(invalid)?).await,
        _ => Err(invalid("usage: message_broker N | script FILE")),
    }
}

//! Fetch expired entries over a second loopback connection. Hits return positive prices.
use std::fmt::Write as _;
use std::io;
use std::time::Instant;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

// The client sends only decimal digits and a final newline in numeric fields.
fn decimal(bytes: &[u8]) -> i64 {
    bytes
        .iter()
        .take_while(|&&b| b != b'\n')
        .fold(0, |n, &b| n * 10 + i64::from(b - b'0'))
}

async fn origin(listener: TcpListener) -> io::Result<()> {
    let mut conn = BufReader::new(listener.accept().await?.0);
    let mut line = String::with_capacity(64);
    let mut reply = String::with_capacity(32);
    loop {
        line.clear();
        if conn.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        let mut fields = line.as_bytes()[4..].split(|&b| b == b' ').map(decimal);
        let item = fields.next().unwrap();
        let tick = fields.next().unwrap();
        let answer = ((item + 3) * 7919 + tick * 31) % 1000003 + 1;
        reply.clear();
        writeln!(reply, "{answer}").unwrap();
        conn.get_mut().write_all(reply.as_bytes()).await?;
    }
}

async fn serve(listener: TcpListener, upstream: std::net::SocketAddr) -> io::Result<()> {
    let mut prices = [(0i64, 0i64); 48];
    let mut source = BufReader::new(TcpStream::connect(upstream).await?);
    let mut text = String::with_capacity(32);
    let mut conn = BufReader::new(listener.accept().await?.0);
    let mut line = String::with_capacity(64);
    let mut reply = String::with_capacity(32);
    loop {
        line.clear();
        if conn.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        let answer: i64 = {
            let mut fields = line.as_bytes()[4..].split(|&b| b == b' ').map(decimal);
            let slot = &mut prices[fields.next().unwrap() as usize];
            let tick = fields.next().unwrap();
            if tick < slot.1 {
                slot.0
            } else {
                source.get_mut().write_all(line.as_bytes()).await?;
                text.clear();
                source.read_line(&mut text).await?;
                let value = decimal(text.as_bytes());
                *slot = (value, tick + 96);
                -value
            }
        };
        reply.clear();
        writeln!(reply, "{answer}").unwrap();
        conn.get_mut().write_all(reply.as_bytes()).await?;
    }
}

// One thread for both ends saves waking another CPU for each message.
#[tokio::main(flavor = "current_thread")]
async fn main() -> io::Result<()> {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    assert!((1..=100000000).contains(&count));
    let origin_listener = TcpListener::bind("127.0.0.1:0").await?;
    let upstream = origin_listener.local_addr()?;
    let backend = tokio::spawn(origin(origin_listener));
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let server = tokio::spawn(serve(listener, upstream));
    let mut times = Vec::with_capacity(count);
    let (mut positive, mut total, mut checksum) = (0, 0i64, 0i64);
    let mut r = 97usize;
    {
        let mut client = BufReader::new(TcpStream::connect(addr).await?);
        let mut request = String::with_capacity(64);
        let mut response = String::with_capacity(32);
        for i in 0..count {
            r = r * 48271 % 2147483647;
            request.clear();
            writeln!(request, "GET {} {}", r % 48, i).unwrap();
            let start = Instant::now();
            client.get_mut().write_all(request.as_bytes()).await?;
            response.clear();
            client.read_line(&mut response).await?;
            times.push(start.elapsed().as_micros() as u64);
            let value: i64 = response.trim_end().parse().unwrap();
            assert_ne!(value, 0);
            if value > 0 {
                positive += 1;
            }
            total += value.abs();
            checksum = (checksum * 131 + value + 1000000007) % 1000000007;
        }
    }
    server.await.unwrap()?;
    backend.await.unwrap()?;
    times.sort_unstable();
    eprintln!(
        "latency_us p50={} p99={} max={}",
        times[count / 2],
        times[count * 99 / 100],
        times[count - 1]
    );
    println!("cache_proxy requests={count} hits={positive} total={total} checksum={checksum}");
    Ok(())
}

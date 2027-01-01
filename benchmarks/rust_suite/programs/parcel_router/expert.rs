//! Quote the longest postal prefix match. Negative quotes use the default region.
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

async fn serve(listener: TcpListener) -> io::Result<()> {
    // A lookup by four-digit district already includes any shorter fallback.
    let mut district = [(0i64, 0i64); 10000];
    for (i, entry) in district.iter_mut().enumerate().skip(1000) {
        let code = i as i64;
        let (prefix, tier) = if code % 17 == 9 {
            (code, 4)
        } else if code / 10 % 11 == 4 {
            (code / 10, 3)
        } else if code / 100 % 7 == 3 {
            (code / 100, 2)
        } else {
            (code / 1000, 1)
        };
        *entry = (prefix % 23, tier);
    }
    let mut conn = BufReader::new(listener.accept().await?.0);
    let mut line = String::with_capacity(64);
    let mut reply = String::with_capacity(32);
    loop {
        line.clear();
        if conn.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        let answer: i64 = {
            let bytes = line.as_bytes();
            let (carrier, tier) = district[decimal(&bytes[6..10]) as usize];
            let mass = decimal(&bytes[12..]);
            let code = carrier * 10000 + 100 + tier * 13 + mass * (carrier + 1);
            if tier > 1 {
                code
            } else {
                -code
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

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let server = tokio::spawn(serve(listener));
    let mut times = Vec::with_capacity(count);
    let (mut positive, mut total, mut checksum) = (0, 0i64, 0i64);
    let mut r = 97usize;
    {
        let mut client = BufReader::new(TcpStream::connect(addr).await?);
        let mut request = String::with_capacity(64);
        let mut response = String::with_capacity(32);
        for _ in 0..count {
            r = r * 48271 % 2147483647;
            request.clear();
            writeln!(
                request,
                "QUOTE {} {}",
                10000 + r % 90000,
                1 + r / 90000 % 60
            )
            .unwrap();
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

    times.sort_unstable();
    eprintln!(
        "latency_us p50={} p99={} max={}",
        times[count / 2],
        times[count * 99 / 100],
        times[count - 1]
    );
    println!("parcel_router requests={count} matched={positive} total={total} checksum={checksum}");
    Ok(())
}

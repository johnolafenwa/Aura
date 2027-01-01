//! Quote the longest postal prefix match. Negative quotes use the default region.
use std::collections::HashMap;
use std::io;
use std::time::Instant;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

fn integer(s: &str) -> i64 {
    s.parse().unwrap()
}

async fn serve(listener: TcpListener) -> io::Result<()> {
    let mut routes = HashMap::new();
    for prefix in 1..10000 {
        let serves = match prefix {
            1..=9 => true,
            10..=99 => prefix % 7 == 3,
            100..=999 => prefix % 11 == 4,
            _ => prefix % 17 == 9,
        };
        if serves {
            routes.insert(prefix, prefix % 23);
        }
    }
    let mut conn = BufReader::new(listener.accept().await?.0);

    loop {
        let mut line = String::new();
        if conn.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        let answer: i64 = {
            let mut fields = line.split_whitespace().skip(1).map(integer);
            let mut prefix = fields.next().unwrap() / 10;
            let mass = fields.next().unwrap();
            let mut tier = 4;
            loop {
                if let Some(&carrier) = routes.get(&prefix) {
                    let fee = 100 + tier * 13 + mass * (carrier + 1);
                    let route = carrier * 10000 + fee;
                    break if tier > 1 { route } else { -route };
                }
                prefix /= 10;
                tier -= 1;
            }
        };
        conn.get_mut()
            .write_all(format!("{answer}\n").as_bytes())
            .await?;
    }
}

async fn run() -> io::Result<()> {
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

        for _ in 0..count {
            r = r * 48271 % 2147483647;
            let request = format!("QUOTE {} {}\n", 10000 + r % 90000, 1 + r / 90000 % 60);
            let start = Instant::now();
            client.get_mut().write_all(request.as_bytes()).await?;
            let mut response = String::new();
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

#[tokio::main]
async fn main() -> io::Result<()> {
    // A task of its own runs on a worker, which is quicker than running in `main`.
    tokio::spawn(run()).await.unwrap()
}

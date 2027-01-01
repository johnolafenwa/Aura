//! Accept batches of eight samples. Signal a high four-batch total with a positive reply.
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
    #[derive(Default, Copy, Clone)]
    struct Samples {
        ring: [i64; 4],
        slot: usize,
        total: i64,
    }
    let mut windows = [Samples::default(); 20];
    let mut conn = BufReader::new(listener.accept().await?.0);
    let mut line = String::with_capacity(64);
    let mut reply = String::with_capacity(32);
    loop {
        line.clear();
        if conn.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        let answer: i64 = {
            let mut fields = line.as_bytes().split(|&b| b == b',').map(decimal);
            let window = &mut windows[fields.next().unwrap() as usize];
            let batch: i64 = fields.sum();
            window.total += batch - window.ring[window.slot];
            window.ring[window.slot] = batch;
            window.slot = (window.slot + 1) % 4;
            if window.total > 16000 {
                window.total + 1
            } else {
                -1 - window.total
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
            write!(request, "{}", r % 20).unwrap();
            let mut sample = r / 20 % 1009;
            for _ in 0..8 {
                write!(request, ",{sample}").unwrap();
                sample = (sample * 37 + 17) % 1009;
            }
            request.push('\n');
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
    println!("metric_ingest requests={count} alarms={positive} total={total} checksum={checksum}");
    Ok(())
}

//! Accept batches of eight samples. Signal a high four-batch total with a positive reply.
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Instant;

fn integer(s: &str) -> i64 {
    s.parse().unwrap()
}

fn serve(listener: TcpListener) -> io::Result<()> {
    let mut windows: HashMap<i64, Vec<i64>> = HashMap::new();
    let mut conn = BufReader::new(listener.accept()?.0);

    loop {
        let mut line = String::new();
        if conn.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let answer: i64 = {
            let mut fields = line.trim_end().split(',').map(integer);
            let sensor = fields.next().unwrap();
            let window = windows.entry(sensor).or_default();
            window.push(fields.sum());
            if window.len() > 4 {
                window.remove(0);
            }
            let total: i64 = window.iter().sum();
            if total > 16000 {
                total + 1
            } else {
                -total - 1
            }
        };
        conn.get_mut().write_all(format!("{answer}\n").as_bytes())?;
    }
}

fn main() -> io::Result<()> {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    assert!((1..=100000000).contains(&count));

    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let server = thread::spawn(move || serve(listener));
    let mut times = Vec::with_capacity(count);
    let (mut positive, mut total, mut checksum) = (0, 0i64, 0i64);
    let mut r = 97usize;
    {
        let mut client = BufReader::new(TcpStream::connect(addr)?);

        for _ in 0..count {
            r = r * 48271 % 2147483647;
            let mut parts = vec![(r % 20).to_string()];
            let mut sample = r / 20 % 1009;
            for _ in 0..8 {
                parts.push(sample.to_string());
                sample = (sample * 37 + 17) % 1009;
            }
            let request = parts.join(",") + "\n";
            let start = Instant::now();
            client.get_mut().write_all(request.as_bytes())?;
            let mut response = String::new();
            client.read_line(&mut response)?;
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
    server.join().unwrap()?;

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

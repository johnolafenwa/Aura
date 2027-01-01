//! Fetch expired entries over a second loopback connection. Hits return positive prices.
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Instant;

fn integer(s: &str) -> i64 {
    s.parse().unwrap()
}

fn origin(listener: TcpListener) -> io::Result<()> {
    let mut conn = BufReader::new(listener.accept()?.0);

    loop {
        let mut line = String::new();
        if conn.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let mut fields = line.split_whitespace().skip(1).map(integer);
        let item = fields.next().unwrap();
        let tick = fields.next().unwrap();
        let answer = ((item + 3) * 7919 + tick * 31) % 1000003 + 1;
        conn.get_mut().write_all(format!("{answer}\n").as_bytes())?;
    }
}

fn serve(listener: TcpListener, upstream: std::net::SocketAddr) -> io::Result<()> {
    let mut prices = HashMap::new();
    let mut source = BufReader::new(TcpStream::connect(upstream)?);
    let mut conn = BufReader::new(listener.accept()?.0);

    loop {
        let mut line = String::new();
        if conn.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let answer: i64 = {
            let mut fields = line.split_whitespace().skip(1).map(integer);
            let item = fields.next().unwrap();
            let tick = fields.next().unwrap();
            match prices.get(&item) {
                Some(&(price, expires)) if tick < expires => price,
                _ => {
                    source.get_mut().write_all(line.as_bytes())?;
                    let mut text = String::new();
                    source.read_line(&mut text)?;
                    let value = integer(text.trim_end());
                    prices.insert(item, (value, tick + 96));
                    -value
                }
            }
        };
        conn.get_mut().write_all(format!("{answer}\n").as_bytes())?;
    }
}

fn main() -> io::Result<()> {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    assert!((1..=100000000).contains(&count));
    let origin_listener = TcpListener::bind("127.0.0.1:0")?;
    let upstream = origin_listener.local_addr()?;
    let backend = thread::spawn(move || origin(origin_listener));
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let server = thread::spawn(move || serve(listener, upstream));
    let mut times = Vec::with_capacity(count);
    let (mut positive, mut total, mut checksum) = (0, 0i64, 0i64);
    let mut r = 97usize;
    {
        let mut client = BufReader::new(TcpStream::connect(addr)?);

        for i in 0..count {
            r = r * 48271 % 2147483647;
            let request = format!("GET {} {}\n", r % 48, i);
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
    backend.join().unwrap()?;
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

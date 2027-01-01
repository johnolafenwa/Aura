//! Charge per-user token buckets in logical ticks. A denial returns negative retry ticks.
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Instant;

fn integer(s: &str) -> i64 {
    s.parse().unwrap()
}

fn serve(listener: TcpListener) -> io::Result<()> {
    let mut buckets = HashMap::new();
    let mut conn = BufReader::new(listener.accept()?.0);

    loop {
        let mut line = String::new();
        if conn.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let answer: i64 = {
            let mut fields = line.split_whitespace().skip(1).map(integer);
            let user = fields.next().unwrap();
            let tick = fields.next().unwrap();
            let cost = fields.next().unwrap();
            let (tokens, last) = buckets.entry(user).or_insert((36, 0));
            *tokens = (*tokens + 2 * (tick - *last)).min(36);
            *last = tick;
            if *tokens < cost {
                -((cost - *tokens + 1) / 2)
            } else {
                *tokens -= cost;
                *tokens + 1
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

        for i in 0..count {
            r = r * 48271 % 2147483647;
            let request = format!("TAKE {} {} {}\n", r % 12, i / 4, 1 + r / 12 % 17);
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
    println!("token_gateway requests={count} allowed={positive} total={total} checksum={checksum}");
    Ok(())
}

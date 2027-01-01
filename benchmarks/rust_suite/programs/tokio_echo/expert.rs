//! A TCP server that sends every line back, Tokio's introductory example, with
//! clients that each wait for one reply before they send the next line. Buffers
//! are reused, whole reads go back without being cut into lines, and Nagle's
//! algorithm is off.
use std::io::Write;
use std::time::Instant;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

async fn serve(mut stream: TcpStream) -> std::io::Result<()> {
    stream.set_nodelay(true)?;
    let mut buffer = [0; 4096];
    loop {
        let length = stream.read(&mut buffer).await?;
        if length == 0 {
            return Ok(());
        }
        stream.write_all(&buffer[..length]).await?;
    }
}

async fn talk(
    address: std::net::SocketAddr,
    client: usize,
    count: usize,
) -> std::io::Result<(usize, Vec<u64>)> {
    let mut stream = TcpStream::connect(address).await?;
    stream.set_nodelay(true)?;
    let mut line = Vec::with_capacity(64);
    let mut reply = [0; 64];
    let mut bytes = 0;
    let mut times = Vec::with_capacity(count);
    for i in 0..count {
        line.clear();
        writeln!(line, "client {client:04} line {i:08} abcdefgh")?;
        let started = Instant::now();
        stream.write_all(&line).await?;
        let reply = &mut reply[..line.len()];
        stream.read_exact(reply).await?;
        assert_eq!(reply, line);
        bytes += reply.len() - 1;
        times.push(started.elapsed().as_micros() as u64);
    }
    Ok((bytes, times))
}

/// Prints the middle, 99th and worst response times to standard error.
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

async fn run(clients: usize, count: usize) -> std::io::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            tokio::spawn(serve(stream));
        }
    });
    let tasks: Vec<_> = (0..clients)
        .map(|client| tokio::spawn(talk(address, client, count)))
        .collect();
    let mut bytes = 0;
    let mut times = Vec::with_capacity(clients * count);
    for task in tasks {
        let (part, part_times) = task.await.unwrap()?;
        bytes += part;
        times.extend(part_times);
    }
    print_latency(times);
    println!(
        "tokio_echo clients={clients} lines={} bytes={bytes}",
        clients * count
    );
    Ok(())
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let clients = std::env::args().nth(1).unwrap().parse().unwrap();
    let count = std::env::args().nth(2).unwrap().parse().unwrap();
    tokio::spawn(run(clients, count)).await.unwrap()
}

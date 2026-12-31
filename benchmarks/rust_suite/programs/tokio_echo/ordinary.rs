//! A TCP server that sends every line back, Tokio's introductory example, with
//! clients that each wait for one reply before they send the next line.
use std::time::Instant;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

async fn serve(stream: TcpStream) -> std::io::Result<()> {
    let (read, mut write) = stream.into_split();
    let mut lines = BufReader::new(read).lines();
    while let Some(line) = lines.next_line().await? {
        write.write_all(format!("{line}\n").as_bytes()).await?;
    }
    Ok(())
}

async fn talk(address: String, client: usize, count: usize) -> std::io::Result<(usize, Vec<u64>)> {
    let (read, mut write) = TcpStream::connect(address).await?.into_split();
    let mut lines = BufReader::new(read).lines();
    let mut bytes = 0;
    let mut times = Vec::new();
    for i in 0..count {
        let line = format!("client {client:04} line {i:08} abcdefgh");
        let started = Instant::now();
        write.write_all(format!("{line}\n").as_bytes()).await?;
        let reply = lines.next_line().await?.expect("the server closed early");
        assert_eq!(reply, line);
        bytes += reply.len();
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

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let clients: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let count: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?.to_string();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            tokio::spawn(serve(stream));
        }
    });
    let tasks: Vec<_> = (0..clients)
        .map(|client| tokio::spawn(talk(address.clone(), client, count)))
        .collect();
    let mut bytes = 0;
    let mut times = Vec::new();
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

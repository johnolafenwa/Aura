//! Sends numbers through bounded channels: five senders into one receiver, the
//! contended job of Tokio's mpsc benchmark, then a chain of three stages.
use tokio::sync::mpsc;

const SENDERS: i64 = 5;
const CAPACITY: usize = 100;

#[tokio::main]
async fn main() {
    let n: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let n = n / SENDERS * SENDERS;
    let (out, mut values) = mpsc::channel(CAPACITY);
    for first in 0..SENDERS {
        let out = out.clone();
        tokio::spawn(async move {
            for i in 0..n / SENDERS {
                out.send(first + i * SENDERS).await.unwrap();
            }
        });
    }
    drop(out);
    let mut sum = 0;
    while let Some(value) = values.recv().await {
        sum += value;
    }

    let (out, mut numbers) = mpsc::channel(CAPACITY);
    tokio::spawn(async move {
        for i in 0..n {
            out.send(i).await.unwrap();
        }
    });
    let (out, mut scrambled) = mpsc::channel(CAPACITY);
    tokio::spawn(async move {
        while let Some(value) = numbers.recv().await {
            out.send(value * 48271 % 2147483647).await.unwrap();
        }
    });
    let (out, mut odd) = mpsc::channel(CAPACITY);
    tokio::spawn(async move {
        while let Some(value) = scrambled.recv().await {
            if value % 2 == 1 {
                out.send(value).await.unwrap();
            }
        }
    });
    let mut kept = 0;
    let mut checksum = 0;
    while let Some(value) = odd.recv().await {
        kept += 1;
        checksum = (checksum * 31 + value) % 1000000007;
    }
    println!("tokio_channels sent={n} sum={sum} kept={kept} checksum={checksum}");
}

//! Sends numbers through bounded channels: five senders into one receiver, the
//! contended job of Tokio's mpsc benchmark, then a chain of three stages. Every
//! receiver takes all waiting values at once, and every sender reserves room for
//! many. The channels hold as many values as in the other versions.
use tokio::sync::mpsc::{self, Receiver, Sender};

const SENDERS: i64 = 5;
const CAPACITY: usize = 100;

/// Sends the values in groups as large as the free room.
async fn send_all(out: &Sender<i64>, mut values: impl ExactSizeIterator<Item = i64>) {
    while values.len() > 0 {
        let room = out
            .reserve_many(values.len().min(CAPACITY / 2))
            .await
            .unwrap();
        for (slot, value) in room.zip(&mut values) {
            slot.send(value);
        }
    }
}

async fn stage(mut values: Receiver<i64>, out: Sender<i64>, change: fn(i64) -> Option<i64>) {
    let mut taken = Vec::with_capacity(CAPACITY);
    while values.recv_many(&mut taken, CAPACITY).await > 0 {
        let mut kept = 0;
        for i in 0..taken.len() {
            if let Some(value) = change(taken[i]) {
                taken[kept] = value;
                kept += 1;
            }
        }
        send_all(&out, taken[..kept].iter().copied()).await;
        taken.clear();
    }
}

struct Numbers(std::ops::Range<i64>, i64, i64);

impl Iterator for Numbers {
    type Item = i64;
    fn next(&mut self) -> Option<i64> {
        self.0.next().map(|i| self.1 + i * self.2)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let left = (self.0.end - self.0.start) as usize;
        (left, Some(left))
    }
}

impl ExactSizeIterator for Numbers {}

async fn run(n: i64) {
    let mut taken = Vec::with_capacity(CAPACITY);
    let (out, mut values) = mpsc::channel(CAPACITY);
    for first in 0..SENDERS {
        let out = out.clone();
        tokio::spawn(async move { send_all(&out, Numbers(0..n / SENDERS, first, SENDERS)).await });
    }
    drop(out);
    let mut sum = 0;
    while values.recv_many(&mut taken, CAPACITY).await > 0 {
        sum += taken.drain(..).sum::<i64>();
    }

    let (out, numbers) = mpsc::channel(CAPACITY);
    tokio::spawn(async move { send_all(&out, Numbers(0..n, 0, 1)).await });
    let (out, scrambled) = mpsc::channel(CAPACITY);
    tokio::spawn(stage(numbers, out, |value| {
        Some(value * 48271 % 2147483647)
    }));
    let (out, mut odd) = mpsc::channel(CAPACITY);
    tokio::spawn(stage(scrambled, out, |value| {
        (value % 2 == 1).then_some(value)
    }));
    let mut kept = 0;
    let mut checksum = 0;
    while odd.recv_many(&mut taken, CAPACITY).await > 0 {
        kept += taken.len();
        for value in taken.drain(..) {
            checksum = (checksum * 31 + value) % 1000000007;
        }
    }
    println!("tokio_channels sent={n} sum={sum} kept={kept} checksum={checksum}");
}

#[tokio::main]
async fn main() {
    let n: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    // On a worker, waking the main task needs no other thread.
    tokio::spawn(run(n / SENDERS * SENDERS)).await.unwrap();
}

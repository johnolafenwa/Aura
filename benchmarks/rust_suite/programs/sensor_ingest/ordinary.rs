//! Bounded acquisition, decompression and smoothing stages.
use tokio::sync::mpsc::{channel, Receiver, Sender};

async fn record(frames: usize, packets: Sender<Vec<i64>>) {
    for i in 0..frames {
        let mut state = i as i64 + 17;
        let mut deltas = Vec::new();
        for _ in 0..64 {
            state = (state * 48271 + 11) % 2147483647;
            deltas.push(state % 31 - 15);
        }
        packets.send(deltas).await.unwrap();
    }
}

async fn decode(mut packets: Receiver<Vec<i64>>, readings: Sender<Vec<i64>>) {
    while let Some(packet) = packets.recv().await {
        let mut value = 1000;
        let mut measured = Vec::new();
        for delta in packet {
            value += delta;
            measured.push(value);
        }
        readings.send(measured).await.unwrap();
    }
}

async fn smooth(mut readings: Receiver<Vec<i64>>, reports: Sender<(i64, i64)>) {
    while let Some(frame) = readings.recv().await {
        let (mut total, mut peak, mut energy) = (0, 0, 0);
        for (i, &sample) in frame.iter().enumerate() {
            total += sample;
            if i >= 8 {
                total -= frame[i - 8]
            }
            if i >= 7 {
                let filtered = total / 8;
                peak = peak.max(filtered);
                energy += (filtered - 1000).pow(2);
            }
        }
        reports.send((peak, energy)).await.unwrap();
    }
}

async fn run() {
    let frames = std::env::args().nth(1).unwrap().parse().unwrap();
    let (mut alarms, mut peaks, mut energy) = (0, 0, 0);
    {
        let (packets, raw) = channel(16);
        let (readings, values) = channel(16);
        let (reports, mut results) = channel(16);
        tokio::spawn(record(frames, packets));
        tokio::spawn(decode(raw, readings));
        tokio::spawn(smooth(values, reports));
        while let Some((peak, power)) = results.recv().await {
            peaks += peak;
            energy += power;
            if peak > 1090 {
                alarms += 1
            }
        }
    }
    println!("sensor_ingest frames={frames} alarms={alarms} peaks={peaks} energy={energy}");
}

#[tokio::main]
async fn main() {
    // A task of its own runs on a worker, which is quicker than running in `main`.
    tokio::spawn(run()).await.unwrap()
}

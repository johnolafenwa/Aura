//! Bounded acquisition, decompression and smoothing stages.
use std::{
    sync::mpsc::{sync_channel, Receiver, SyncSender},
    thread,
};

fn record(frames: usize, packets: SyncSender<Vec<i64>>) {
    for i in 0..frames {
        let mut state = i as i64 + 17;
        let mut deltas = Vec::new();
        for _ in 0..64 {
            state = (state * 48271 + 11) % 2147483647;
            deltas.push(state % 31 - 15);
        }
        packets.send(deltas).unwrap();
    }
}

fn decode(packets: Receiver<Vec<i64>>, readings: SyncSender<Vec<i64>>) {
    for packet in packets {
        let mut value = 1000;
        let mut measured = Vec::new();
        for delta in packet {
            value += delta;
            measured.push(value);
        }
        readings.send(measured).unwrap();
    }
}

fn smooth(readings: Receiver<Vec<i64>>, reports: SyncSender<(i64, i64)>) {
    for frame in readings {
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
        reports.send((peak, energy)).unwrap();
    }
}

fn main() {
    let frames = std::env::args().nth(1).unwrap().parse().unwrap();
    let (mut alarms, mut peaks, mut energy) = (0, 0, 0);
    thread::scope(|scope| {
        let (packets, raw) = sync_channel(16);
        let (readings, values) = sync_channel(16);
        let (reports, results) = sync_channel(16);
        scope.spawn(move || record(frames, packets));
        scope.spawn(move || decode(raw, readings));
        scope.spawn(move || smooth(values, reports));
        for (peak, power) in results {
            peaks += peak;
            energy += power;
            if peak > 1090 {
                alarms += 1
            }
        }
    });
    println!("sensor_ingest frames={frames} alarms={alarms} peaks={peaks} energy={energy}");
}

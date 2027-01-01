//! Each worker fuses all stages on a contiguous frame range. Eight samples
//! in a ring suffice for the moving mean. No frame allocation is needed.
use std::thread;

fn summarize(lo: usize, hi: usize) -> (u64, u64, u64) {
    let (mut alarms, mut peaks, mut energy) = (0, 0, 0);
    for i in lo..hi {
        let mut state = i as u64 + 17;
        let mut ring = [0i32; 8];
        let (mut value, mut sum, mut peak) = (1000, 0, 0);
        for j in 0..64 {
            state = (state * 48271 + 11) % 2147483647;
            value += (state % 31) as i32 - 15;
            sum += value - ring[j % 8];
            ring[j % 8] = value;
            if j >= 7 {
                let mean = sum / 8;
                peak = peak.max(mean);
                energy += (mean - 1000).pow(2) as u64;
            }
        }
        alarms += u64::from(peak > 1090);
        peaks += peak as u64;
    }
    (alarms, peaks, energy)
}

fn main() {
    let frames: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut workers = Vec::new();
    for i in 0..4 {
        workers.push(thread::spawn(move || {
            summarize(frames * i / 4, frames * (i + 1) / 4)
        }));
    }
    let (mut alarms, mut peaks, mut energy) = (0, 0, 0);
    for w in workers {
        let (warnings, total, power) = w.join().unwrap();
        alarms += warnings;
        peaks += total;
        energy += power;
    }
    println!("sensor_ingest frames={frames} alarms={alarms} peaks={peaks} energy={energy}");
}

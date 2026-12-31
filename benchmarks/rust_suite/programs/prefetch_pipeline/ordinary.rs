//! Prepares training batches ahead of the model, as PyTorch's DataLoader does with workers.
//!
//! One thread reads packed images from disk. Several workers unpack, smooth and normalise
//! them, and the main thread puts the results back in order and builds batches. Bounded
//! channels keep any stage from getting too far ahead.
use crossbeam_channel::{bounded, Receiver, Sender};
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::thread;

const WORKERS: usize = 4;
const AHEAD: usize = 64;
const BATCH: usize = 32;
const SIDE: usize = 48;
const CHANNELS: usize = 3;
const VALUES: usize = SIDE * SIDE * CHANNELS;
const SHARD_RECORDS: usize = 256;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state as usize
    }
}

fn shard_path(directory: &str, number: usize) -> String {
    format!("{directory}/images-{number:04}.bin")
}

/// A record is a label, the length of the image in bytes, and the image as pairs of a run
/// length and a value.
fn write_shards(directory: &str, records: usize, rng: &mut Rng) -> io::Result<()> {
    for first in (0..records).step_by(SHARD_RECORDS) {
        let path = shard_path(directory, first / SHARD_RECORDS);
        let mut file = BufWriter::new(File::create(path)?);
        for _ in first..records.min(first + SHARD_RECORDS) {
            let mut image = Vec::new();
            let mut left = VALUES;
            while left > 0 {
                let r = rng.next();
                let run = left.min(1 + r % 24);
                image.push(run as u8);
                image.push((r >> 8) as u8);
                left -= run;
            }
            file.write_all(&[(rng.next() % 10) as u8])?;
            file.write_all(&(image.len() as u16).to_le_bytes())?;
            file.write_all(&image)?;
        }
        file.flush()?;
    }
    Ok(())
}

struct Packed {
    index: usize,
    label: u8,
    image: Vec<u8>,
}

struct Prepared {
    index: usize,
    label: u8,
    brightness: i64,
    pixels: Vec<f32>,
}

fn read_shard(path: &str, first: usize, out: &Sender<Packed>) -> io::Result<usize> {
    let mut index = first;
    let mut file = BufReader::new(File::open(path)?);
    let mut header = [0; 3];
    loop {
        match file.read_exact(&mut header) {
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(index),
            result => result?,
        }
        let mut image = vec![0; u16::from_le_bytes([header[1], header[2]]) as usize];
        file.read_exact(&mut image)?;
        let packed = Packed {
            index,
            label: header[0],
            image,
        };
        out.send(packed).map_err(io::Error::other)?;
        index += 1;
    }
}

fn read_all(directory: &str, shards: usize, epochs: usize, out: Sender<Packed>) -> io::Result<()> {
    let mut index = 0;
    for _ in 0..epochs {
        for number in 0..shards {
            index = read_shard(&shard_path(directory, number), index, &out)?;
        }
    }
    Ok(())
}

fn unpack(image: &[u8]) -> Vec<i64> {
    let mut values = Vec::with_capacity(VALUES);
    for run in image.chunks(2) {
        values.extend(std::iter::repeat_n(run[1] as i64, run[0] as usize));
    }
    values
}

/// Blends each pixel with its neighbours in the row. The ends of a row stay as they are.
fn smooth(values: &[i64]) -> Vec<i64> {
    let mut result = values.to_vec();
    let row = SIDE * CHANNELS;
    for start in (0..VALUES).step_by(row) {
        for i in start + CHANNELS..start + row - CHANNELS {
            result[i] = (values[i - CHANNELS] + 2 * values[i] + values[i + CHANNELS]) / 4;
        }
    }
    result
}

fn prepare(packed: &Packed) -> Prepared {
    let values = smooth(&unpack(&packed.image));
    let sum: i64 = values.iter().sum();
    let squares: i64 = values.iter().map(|value| value * value).sum();
    let mean = sum as f64 / VALUES as f64;
    let variance = squares as f64 / VALUES as f64 - mean * mean;
    let scale = 1.0 / variance.sqrt().max(1.0);
    Prepared {
        index: packed.index,
        label: packed.label,
        brightness: sum,
        pixels: values
            .iter()
            .map(|&value| ((value as f64 - mean) * scale) as f32)
            .collect(),
    }
}

fn work(jobs: Receiver<Packed>, out: Sender<Prepared>) {
    for packed in jobs {
        if out.send(prepare(&packed)).is_err() {
            break;
        }
    }
}

#[derive(Default)]
struct Batch {
    labels: Vec<u8>,
    brightness: Vec<i64>,
    pixels: Vec<f32>,
}

#[derive(Default)]
struct Totals {
    batches: usize,
    images: usize,
    contrast: f64,
    checksum: i64,
}

impl Totals {
    fn add(&mut self, batch: &Batch) {
        for (brightness, &label) in batch.brightness.iter().zip(&batch.labels) {
            self.checksum = (self.checksum * 31 + brightness * 10 + label as i64) % 1000000007;
        }
        let sum: f64 = batch.pixels.iter().map(|&pixel| (pixel as f64).abs()).sum();
        self.contrast += sum;
        self.images += batch.labels.len();
        self.batches += 1;
    }
}

/// Holds results that came early until the ones before them are here.
fn collect(count: usize, results: Receiver<Prepared>) -> Totals {
    let mut totals = Totals::default();
    let mut waiting = HashMap::new();
    let mut batch = Batch::default();
    let mut next = 0;
    for item in results {
        waiting.insert(item.index, item);
        while let Some(item) = waiting.remove(&next) {
            batch.labels.push(item.label);
            batch.brightness.push(item.brightness);
            batch.pixels.extend(item.pixels);
            next += 1;
            if batch.labels.len() == BATCH || next == count {
                totals.add(&batch);
                batch = Batch::default();
            }
        }
    }
    totals
}

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let directory = &args[1];
    let records: usize = args[2].parse().unwrap();
    let epochs: usize = args[3].parse().unwrap();
    write_shards(directory, records, &mut Rng { state: 311 })?;
    let shards = records.div_ceil(SHARD_RECORDS);
    let (send_job, jobs) = bounded(AHEAD);
    let (send_result, results) = bounded(AHEAD);
    let totals = thread::scope(|scope| {
        let reader = scope.spawn(move || read_all(directory, shards, epochs, send_job));
        for _ in 0..WORKERS {
            let (jobs, out) = (jobs.clone(), send_result.clone());
            scope.spawn(move || work(jobs, out));
        }
        drop((jobs, send_result));
        let totals = collect(records * epochs, results);
        reader.join().unwrap().map(|()| totals)
    })?;
    println!(
        "prefetch_pipeline images={} batches={} contrast={:.5} checksum={}",
        totals.images,
        totals.batches,
        totals.contrast / (totals.images * VALUES) as f64,
        totals.checksum
    );
    Ok(())
}

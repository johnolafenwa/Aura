//! Prepares training batches ahead of the model, as PyTorch's DataLoader does with workers.
//!
//! Every worker prepares a whole batch at a time into its own memory with rayon, which keeps
//! the order, so nothing has to be sorted out or handed over one image at a time.
use rayon::prelude::*;
use std::fs;
use std::io;

const BATCH: usize = 32;
const SIDE: usize = 48;
const CHANNELS: usize = 3;
const ROW: usize = SIDE * CHANNELS;
const VALUES: usize = SIDE * ROW;
const SHARD_RECORDS: usize = 256;
/// The batches that are in memory at the same time.
const AHEAD: usize = 8;

struct Rng {
    state: u64,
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

fn write_shards(directory: &str, records: usize, rng: &mut Rng) -> io::Result<()> {
    let mut data = Vec::new();
    for first in (0..records).step_by(SHARD_RECORDS) {
        data.clear();
        for _ in first..records.min(first + SHARD_RECORDS) {
            let start = data.len();
            data.extend([0; 3]);
            let mut left = VALUES;
            while left > 0 {
                let r = rng.next();
                let run = left.min(1 + r % 24);
                data.extend([run as u8, (r >> 8) as u8]);
                left -= run;
            }
            let length = (data.len() - start - 3) as u16;
            data[start] = (rng.next() % 10) as u8;
            data[start + 1..start + 3].copy_from_slice(&length.to_le_bytes());
        }
        fs::write(shard_path(directory, first / SHARD_RECORDS), &data)?;
    }
    Ok(())
}

/// The label and the packed image of each record in a shard.
fn split(shard: &[u8]) -> io::Result<Vec<(u8, &[u8])>> {
    let mut records = Vec::with_capacity(SHARD_RECORDS);
    let mut rest = shard;
    while let Some((&[label, low, high], after)) = rest.split_first_chunk::<3>() {
        let length = u16::from_le_bytes([low, high]) as usize;
        let (image, after) = after
            .split_at_checked(length)
            .ok_or(io::ErrorKind::InvalidData)?;
        records.push((label, image));
        rest = after;
    }
    Ok(records)
}

/// One batch and what the checksum needs from it.
struct Prepared {
    pixels: Vec<[f32; VALUES]>,
    brightness: Vec<(u8, u32)>,
    contrast: f64,
}

/// Unpacks, smooths and normalises one image, and returns the sum of its values.
fn prepare(image: &[u8], pixels: &mut [f32; VALUES]) -> u32 {
    // Runs are written 24 values at a time, so there is room for one after the end.
    let mut values = [0u8; VALUES + 32];
    let mut at = 0;
    for &[run, value] in image.as_chunks::<2>().0 {
        values[at..at + 24].fill(value);
        at += run as usize;
    }
    let mut smoothed = [0u8; VALUES];
    let (mut sum, mut squares) = (0, 0);
    for (from, to) in values
        .as_chunks::<ROW>()
        .0
        .iter()
        .zip(smoothed.as_chunks_mut::<ROW>().0)
    {
        *to = *from;
        for i in CHANNELS..ROW - CHANNELS {
            let around = from[i - CHANNELS] as u16 + from[i + CHANNELS] as u16;
            to[i] = ((around + 2 * from[i] as u16) >> 2) as u8;
        }
        sum += to.iter().map(|&value| value as u32).sum::<u32>();
        squares += to
            .iter()
            .map(|&value| value as u32 * value as u32)
            .sum::<u32>();
    }
    let mean = sum as f64 / VALUES as f64;
    let variance = squares as f64 / VALUES as f64 - mean * mean;
    let scale = (1.0 / variance.sqrt().max(1.0)) as f32;
    let shift = mean as f32 * scale;
    for (pixel, &value) in pixels.iter_mut().zip(&smoothed) {
        *pixel = value as f32 * scale - shift;
    }
    sum
}

fn contrast(pixels: &[f32; VALUES]) -> f64 {
    let mut sum = 0.0;
    for row in pixels.as_chunks::<ROW>().0 {
        let mut lanes = [0.0; 8];
        for part in row.as_chunks::<8>().0 {
            for (lane, value) in lanes.iter_mut().zip(part) {
                *lane += value.abs();
            }
        }
        sum += lanes.iter().sum::<f32>() as f64;
    }
    sum
}

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let records: usize = args[2].parse().unwrap();
    let epochs: usize = args[3].parse().unwrap();
    write_shards(&args[1], records, &mut Rng { state: 311 })?;
    let mut batches: Vec<Prepared> = (0..AHEAD)
        .map(|_| Prepared {
            pixels: vec![[0.0; VALUES]; BATCH],
            brightness: Vec::with_capacity(BATCH),
            contrast: 0.0,
        })
        .collect();
    let (mut images, mut made, mut total, mut checksum) = (0, 0, 0.0, 0);
    // A batch may start in one shard, or epoch, and end in the next.
    let shards = (0..records.div_ceil(SHARD_RECORDS))
        .map(|number| fs::read(shard_path(&args[1], number)))
        .collect::<io::Result<Vec<_>>>()?;
    let mut known = Vec::with_capacity(records);
    for shard in &shards {
        known.extend(split(shard)?);
    }
    let count = records * epochs;
    for first in (0..count).step_by(BATCH * AHEAD) {
        let last = count.min(first + BATCH * AHEAD);
        let used = (last - first).div_ceil(BATCH);
        batches[..used]
            .par_iter_mut()
            .enumerate()
            .for_each(|(number, batch)| {
                let start = first + number * BATCH;
                batch.brightness.clear();
                batch.contrast = 0.0;
                for (index, pixels) in (start..last).zip(&mut batch.pixels) {
                    let (label, image) = known[index % records];
                    batch.brightness.push((label, prepare(image, pixels)));
                    batch.contrast += contrast(pixels);
                }
            });
        for batch in &batches[..used] {
            for &(label, sum) in &batch.brightness {
                checksum = (checksum * 31 + sum as u64 * 10 + label as u64) % 1000000007;
            }
            images += batch.brightness.len();
            total += batch.contrast;
            made += 1;
        }
    }
    println!(
        "prefetch_pipeline images={images} batches={made} contrast={:.5} checksum={checksum}",
        total / (images * VALUES) as f64
    );
    Ok(())
}

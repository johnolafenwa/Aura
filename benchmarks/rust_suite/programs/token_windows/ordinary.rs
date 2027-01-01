//! Builds training batches from a file of 16-bit tokens, as nanoGPT's get_batch does.
//!
//! Each row is a random window of the mapped file, and its targets are one token later.
//! The token after the end of a document is not a target. Only the batches are timed as work.
use memmap2::Mmap;
use std::fs::{self, File};
use std::io;
use std::time::Instant;

const ROWS: usize = 16;
const WINDOW: usize = 256;
const VOCABULARY: i64 = 50257;
const END_OF_TEXT: i64 = 50256;
const IGNORE: i64 = -100;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// Documents are about 300 tokens long.
fn write_tokens(path: &str, count: usize, rng: &mut Rng) -> io::Result<()> {
    let mut data = Vec::with_capacity(count * 2);
    for _ in 0..count {
        let r = rng.next();
        let token = if r % 307 == 0 {
            END_OF_TEXT
        } else {
            r % (VOCABULARY - 1)
        };
        data.extend((token as u16).to_le_bytes());
    }
    fs::write(path, data)
}

struct Batch {
    inputs: Vec<i64>,
    targets: Vec<i64>,
}

fn get_batch(data: &[u8], starts: &[usize]) -> Batch {
    let mut inputs = Vec::with_capacity(starts.len() * WINDOW);
    let mut targets = Vec::with_capacity(starts.len() * WINDOW);
    for start in starts {
        let window = &data[start * 2..(start + WINDOW + 1) * 2];
        let token =
            |place: usize| u16::from_le_bytes([window[place * 2], window[place * 2 + 1]]) as i64;
        for column in 0..WINDOW {
            inputs.push(token(column));
            targets.push(if token(column) == END_OF_TEXT {
                IGNORE
            } else {
                token(column + 1)
            });
        }
    }
    Batch { inputs, targets }
}

#[derive(Default)]
struct Totals {
    ignored: usize,
    input_sum: i64,
    checksum: i64,
}

impl Totals {
    fn add(&mut self, batch: &Batch) {
        self.input_sum += batch.inputs.iter().sum::<i64>();
        let mut weighted = 0;
        for (place, &target) in batch.targets.iter().enumerate() {
            if target == IGNORE {
                self.ignored += 1;
            } else {
                weighted += target * (place as i64 + 1);
            }
        }
        self.checksum = (self.checksum * 31 + weighted) % 1000000007;
    }
}

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let count = args[2].parse().unwrap();
    let batches: usize = args[3].parse().unwrap();
    let mut rng = Rng { state: 302 };
    let path = format!("{}/train.bin", args[1]);
    write_tokens(&path, count, &mut rng)?;
    let mut totals = Totals::default();
    let started = Instant::now();
    // SAFETY: nothing else changes the file while it is mapped.
    let data = unsafe { Mmap::map(&File::open(&path)?)? };
    let tokens = data.len() / 2;
    for _ in 0..batches {
        let starts: Vec<usize> = (0..ROWS)
            .map(|_| rng.next() as usize % (tokens - WINDOW))
            .collect();
        let batch = get_batch(&data, &starts);
        totals.add(&batch);
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    println!(
        "token_windows tokens={count} batches={batches} ignored={} input_sum={} checksum={}",
        totals.ignored, totals.input_sum, totals.checksum
    );
    Ok(())
}

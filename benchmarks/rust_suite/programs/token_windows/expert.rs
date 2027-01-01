//! Builds training batches from a file of 16-bit tokens, as nanoGPT's get_batch does.
//!
//! Reuses one batch, and sums each row while the tokens are at hand.
use memmap2::Mmap;
use std::fs::{self, File};
use std::hint::black_box;
use std::io;
use std::time::Instant;

const ROWS: usize = 16;
const WINDOW: usize = 256;
const VOCABULARY: u64 = 50257;
const END_OF_TEXT: u16 = 50256;
const IGNORE: i32 = -100;

struct Rng {
    state: u64,
}

impl Rng {
    fn next(&mut self) -> u64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn write_tokens(path: &str, count: usize, rng: &mut Rng) -> io::Result<()> {
    let mut data = Vec::with_capacity(count * 2);
    for _ in 0..count {
        let r = rng.next();
        let token = if r.is_multiple_of(307) {
            END_OF_TEXT
        } else {
            (r % (VOCABULARY - 1)) as u16
        };
        data.extend_from_slice(&token.to_le_bytes());
    }
    fs::write(path, data)
}

struct Batch {
    inputs: [[i64; WINDOW]; ROWS],
    targets: [[i64; WINDOW]; ROWS],
}

/// Fills one row. Returns its ignored targets, the sum of its inputs, and the plain and
/// weighted sums of its targets.
fn fill_row(
    window: &[u8],
    inputs: &mut [i64; WINDOW],
    targets: &mut [i64; WINDOW],
) -> (u32, u32, u32, u32) {
    let mut tokens = [0u16; WINDOW + 1];
    for (token, bytes) in tokens.iter_mut().zip(window.as_chunks::<2>().0) {
        *token = u16::from_le_bytes(*bytes);
    }
    let (now, next) = (&tokens[..WINDOW], &tokens[1..]);
    let mut used = [0u16; WINDOW];
    for ((used, token), next) in used.iter_mut().zip(now).zip(next) {
        *used = if *token == END_OF_TEXT { 0 } else { *next };
    }
    for (input, token) in inputs.iter_mut().zip(now) {
        *input = *token as i64;
    }
    for ((target, token), used) in targets.iter_mut().zip(now).zip(&used) {
        let ignored = -((*token == END_OF_TEXT) as i32);
        *target = (*used as i32 | (ignored & IGNORE)) as i64;
    }
    let ignored = now.iter().map(|&token| (token == END_OF_TEXT) as u32).sum();
    let input_sum = now.iter().map(|&token| token as u32).sum();
    let sum = used.iter().map(|&target| target as u32).sum();
    let weighted = used
        .iter()
        .zip(1u32..)
        .map(|(&target, weight)| target as u32 * weight)
        .sum();
    (ignored, input_sum, sum, weighted)
}

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let count = args[2].parse().unwrap();
    let batches: usize = args[3].parse().unwrap();
    let mut rng = Rng { state: 302 };
    let path = format!("{}/train.bin", args[1]);
    write_tokens(&path, count, &mut rng)?;
    let (mut ignored, mut input_sum, mut checksum) = (0, 0, 0);
    let started = Instant::now();
    // SAFETY: nothing else changes the file while it is mapped.
    let data = unsafe { Mmap::map(&File::open(&path)?)? };
    let tokens = data.len() / 2;
    let mut batch = Batch {
        inputs: [[0; WINDOW]; ROWS],
        targets: [[0; WINDOW]; ROWS],
    };
    for _ in 0..batches {
        let mut batch_weighted = 0;
        for (row, (inputs, targets)) in batch.inputs.iter_mut().zip(&mut batch.targets).enumerate()
        {
            let start = rng.next() as usize % (tokens - WINDOW);
            let window = &data[start * 2..(start + WINDOW + 1) * 2];
            let (skipped, inputs, sum, weighted) = fill_row(window, inputs, targets);
            ignored += skipped as u64;
            input_sum += inputs as u64;
            batch_weighted += weighted as u64 + sum as u64 * (row * WINDOW) as u64;
        }
        black_box(&batch);
        checksum = (checksum * 31 + batch_weighted) % 1000000007;
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    println!(
        "token_windows tokens={count} batches={batches} ignored={ignored} input_sum={input_sum} checksum={checksum}"
    );
    Ok(())
}

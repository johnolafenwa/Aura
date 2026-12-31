//! Groups training samples by length so that padded batches waste little space.
//!
//! Samples arrive in a stream. Each goes to the bucket for its length, and a full bucket
//! becomes one padded batch with a mask and targets. Long buckets hold fewer rows, so that
//! every batch has about the same number of tokens. Batches without buckets are made too.

const BOUNDS: [usize; 9] = [16, 32, 64, 96, 128, 192, 256, 384, 512];
const BATCH_TOKENS: usize = 8192;
const PLAIN_ROWS: usize = 32;
const PAD: i32 = 0;
const IGNORE: i32 = -100;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state as usize
    }
}

struct Sample {
    prompt: usize,
    tokens: Vec<i32>,
}

/// Most samples are short and a few are long. The first tokens are the prompt.
fn make_sample(rng: &mut Rng) -> Sample {
    let limit = BOUNDS[rng.next() % 9];
    let length = 4 + rng.next() % (limit - 3);
    let tokens = (0..length)
        .map(|_| (1 + rng.next() % 31999) as i32)
        .collect();
    Sample {
        prompt: rng.next() % (length / 2),
        tokens,
    }
}

struct Batch {
    rows: usize,
    width: usize,
    inputs: Vec<i32>,
    mask: Vec<i32>,
    targets: Vec<i32>,
}

/// Pads every sample to the longest one. Prompt and padding are not targets.
fn collate(samples: &[Sample]) -> Batch {
    let rows = samples.len();
    let width = samples.iter().map(|sample| sample.tokens.len()).max();
    let width = width.unwrap_or(0);
    let mut inputs = vec![PAD; rows * width];
    let mut mask = vec![0; rows * width];
    let mut targets = vec![IGNORE; rows * width];
    for (row, sample) in samples.iter().enumerate() {
        for (column, &token) in sample.tokens.iter().enumerate() {
            inputs[row * width + column] = token;
            mask[row * width + column] = 1;
            if column > sample.prompt {
                targets[row * width + column - 1] = token;
            }
        }
    }
    Batch {
        rows,
        width,
        inputs,
        mask,
        targets,
    }
}

#[derive(Default)]
struct Totals {
    batches: usize,
    tokens: i64,
    cells: usize,
    trained: usize,
    checksum: i64,
}

impl Totals {
    fn add(&mut self, batch: &Batch) {
        let mut sum = 0;
        for row in 0..batch.rows {
            for column in 0..batch.width {
                let at = row * batch.width + column;
                self.tokens += batch.mask[at] as i64;
                sum += batch.inputs[at] as i64 * (column as i64 + 1);
                if batch.targets[at] != IGNORE {
                    self.trained += 1;
                    sum += batch.targets[at] as i64 * (row as i64 + 1);
                }
            }
        }
        self.batches += 1;
        self.cells += batch.rows * batch.width;
        self.checksum = (self.checksum * 31 + sum) % 1000000007;
    }

    fn fill(&self) -> f64 {
        100.0 * self.tokens as f64 / self.cells as f64
    }
}

fn bucket_for(length: usize) -> usize {
    BOUNDS
        .iter()
        .position(|&bound| length <= bound)
        .unwrap_or(BOUNDS.len() - 1)
}

fn bucket_batches(count: usize, rng: &mut Rng) -> Totals {
    let mut totals = Totals::default();
    let mut buckets: Vec<Vec<Sample>> = BOUNDS.iter().map(|_| Vec::new()).collect();
    for _ in 0..count {
        let sample = make_sample(rng);
        let number = bucket_for(sample.tokens.len());
        let bucket = &mut buckets[number];
        bucket.push(sample);
        if bucket.len() * BOUNDS[number] >= BATCH_TOKENS {
            totals.add(&collate(bucket));
            bucket.clear();
        }
    }
    for bucket in &buckets {
        if !bucket.is_empty() {
            totals.add(&collate(bucket));
        }
    }
    totals
}

fn plain_batches(count: usize, rng: &mut Rng) -> Totals {
    let mut totals = Totals::default();
    let mut samples = Vec::new();
    for _ in 0..count {
        samples.push(make_sample(rng));
        if samples.len() == PLAIN_ROWS {
            totals.add(&collate(&samples));
            samples.clear();
        }
    }
    if !samples.is_empty() {
        totals.add(&collate(&samples));
    }
    totals
}

fn main() {
    let count = std::env::args().nth(1).unwrap().parse().unwrap();
    let bucketed = bucket_batches(count, &mut Rng { state: 305 });
    let plain = plain_batches(count, &mut Rng { state: 305 });
    println!(
        "length_buckets samples={count} tokens={} trained={} batches={} fill={:.2} checksum={} plain_batches={} plain_fill={:.2} plain_checksum={}",
        bucketed.tokens,
        bucketed.trained,
        bucketed.batches,
        bucketed.fill(),
        bucketed.checksum,
        plain.batches,
        plain.fill(),
        plain.checksum
    );
}

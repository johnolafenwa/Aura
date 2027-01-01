//! Groups training samples by length so that padded batches waste little space.
//!
//! Each bucket is one flat list of tokens, the batches are reused, and whole rows are
//! copied and added up at a time.

const BOUNDS: [usize; 9] = [16, 32, 64, 96, 128, 192, 256, 384, 512];
const BATCH_TOKENS: usize = 8192;
const PLAIN_ROWS: usize = 32;
const PAD: i32 = 0;
const IGNORE: i32 = -100;

struct Rng {
    state: u64,
}

impl Rng {
    #[inline]
    fn next(&mut self) -> usize {
        let product = self.state * 48271;
        let folded = (product & 0x7fffffff) + (product >> 31);
        self.state = if folded >= 0x7fffffff {
            folded - 0x7fffffff
        } else {
            folded
        };
        self.state as usize
    }
}

/// Samples that wait for a batch: their tokens in a row, with each length and prompt.
#[derive(Default)]
struct Bucket {
    tokens: Vec<i32>,
    samples: Vec<(usize, usize)>,
}

impl Bucket {
    fn clear(&mut self) {
        self.tokens.clear();
        self.samples.clear();
    }
}

#[derive(Default)]
struct Batch {
    inputs: Vec<i32>,
    mask: Vec<i32>,
    targets: Vec<i32>,
}

impl Batch {
    /// Fills the batch and returns its width.
    fn collate(&mut self, bucket: &Bucket) -> usize {
        let width = bucket.samples.iter().map(|sample| sample.0).max();
        let width = width.unwrap_or(0);
        self.inputs.clear();
        self.mask.clear();
        self.targets.clear();
        let mut rest = &bucket.tokens[..];
        let mut end = 0;
        for &(length, prompt) in &bucket.samples {
            let tokens;
            (tokens, rest) = rest.split_at(length);
            end += width;
            self.inputs.extend_from_slice(tokens);
            self.inputs.resize(end, PAD);
            self.mask.resize(end - width + length, 1);
            self.mask.resize(end, 0);
            self.targets.resize(end - width + prompt, IGNORE);
            self.targets.extend_from_slice(&tokens[prompt + 1..]);
            self.targets.resize(end, IGNORE);
        }
        width
    }
}

#[derive(Default)]
struct Totals {
    batches: usize,
    tokens: usize,
    cells: usize,
    trained: usize,
    checksum: u64,
}

impl Totals {
    fn add(&mut self, batch: &Batch, width: usize) {
        let mut sum = 0;
        let rows = batch
            .inputs
            .chunks_exact(width)
            .zip(batch.mask.chunks_exact(width))
            .zip(batch.targets.chunks_exact(width));
        for (row, ((inputs, mask), targets)) in rows.enumerate() {
            self.tokens += mask.iter().sum::<i32>() as usize;
            // At most 512 * 512 / 2 * 32000, which fits u32 only in two parts.
            let (first, second) = inputs.split_at(width / 2);
            sum += weighted(first, 1) + weighted(second, width as u32 / 2 + 1);
            let (mut trained, mut target_sum) = (0, 0);
            for &target in targets {
                let used = target != IGNORE;
                trained += used as u32;
                target_sum += if used { target as u32 } else { 0 };
            }
            self.trained += trained as usize;
            sum += target_sum as u64 * (row as u64 + 1);
        }
        self.batches += 1;
        self.cells += batch.inputs.len();
        self.checksum = (self.checksum * 31 + sum) % 1000000007;
    }

    fn fill(&self) -> f64 {
        100.0 * self.tokens as f64 / self.cells as f64
    }
}

fn weighted(tokens: &[i32], first: u32) -> u64 {
    tokens
        .iter()
        .zip(first..)
        .map(|(&token, weight)| token as u32 * weight)
        .sum::<u32>() as u64
}

/// Puts each sample in the bucket that `pick` names, and makes a batch when `full` says so.
fn make_batches(
    count: usize,
    pick: impl Fn(usize) -> usize,
    full: impl Fn(usize, usize) -> bool,
) -> Totals {
    let mut rng = Rng { state: 305 };
    let mut totals = Totals::default();
    let mut batch = Batch::default();
    let mut buckets: [Bucket; 9] = Default::default();
    for _ in 0..count {
        let limit = BOUNDS[rng.next() % 9];
        let length = 4 + rng.next() % (limit - 3);
        let number = pick(length);
        let bucket = &mut buckets[number];
        bucket
            .tokens
            .extend((0..length).map(|_| (1 + rng.next() % 31999) as i32));
        bucket.samples.push((length, rng.next() % (length / 2)));
        if full(number, bucket.samples.len()) {
            let width = batch.collate(bucket);
            totals.add(&batch, width);
            bucket.clear();
        }
    }
    for bucket in &buckets {
        if !bucket.samples.is_empty() {
            let width = batch.collate(bucket);
            totals.add(&batch, width);
        }
    }
    totals
}

fn main() {
    let count = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut bucket_of = [0; BOUNDS[8] + 1];
    for (length, bucket) in bucket_of.iter_mut().enumerate() {
        *bucket = BOUNDS.iter().position(|&bound| length <= bound).unwrap();
    }
    let bucketed = make_batches(
        count,
        |length| bucket_of[length],
        |number, rows| rows * BOUNDS[number] >= BATCH_TOKENS,
    );
    let plain = make_batches(count, |_| 0, |_, rows| rows == PLAIN_ROWS);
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

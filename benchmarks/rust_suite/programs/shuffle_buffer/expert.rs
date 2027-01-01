//! Streams text records from many shard files in shuffled order, with a bounded buffer.
//!
//! Reads whole shards into a few reused buffers, and shuffles small copy records that hold
//! only what a batch uses.
use memchr::memchr;
use std::fs::File;
use std::io::{self, Read, Write};

const SHARD_RECORDS: usize = 1000;
const OPEN_SHARDS: usize = 4;
const BATCH: usize = 32;
const WORDS: [&str; 12] = [
    "loss", "model", "a", "gradient", "the", "of", "token", "batch", "weights", "is", "learning",
    "to",
];

struct Rng {
    state: u64,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state as usize
    }
}

#[derive(Clone, Copy)]
struct Record {
    id: u32,
    label: u16,
    length: u16,
}

fn shard_path(directory: &str, number: usize) -> String {
    format!("{directory}/part-{number:05}.tsv")
}

fn write_shards(directory: &str, shards: usize, rng: &mut Rng) -> io::Result<()> {
    let mut data = Vec::new();
    let mut digits = itoa::Buffer::new();
    let mut words = Vec::new();
    for number in 0..shards {
        data.clear();
        for place in 0..SHARD_RECORDS {
            words.clear();
            for _ in 0..3 + rng.next() % 12 {
                words.push(rng.next() % 12);
            }
            data.extend_from_slice(digits.format(number * SHARD_RECORDS + place).as_bytes());
            data.push(b'\t');
            data.push(b'0' + (rng.next() % 10) as u8);
            data.push(b'\t');
            for &word in &words {
                data.extend_from_slice(WORDS[word].as_bytes());
                data.push(b' ');
            }
            *data.last_mut().unwrap() = b'\n';
        }
        File::create(shard_path(directory, number))?.write_all(&data)?;
    }
    Ok(())
}

fn number(digits: &[u8]) -> io::Result<u32> {
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(digits
        .iter()
        .fold(0, |value, digit| value * 10 + (digit - b'0') as u32))
}

struct OpenShard {
    data: Vec<u8>,
    at: usize,
}

impl OpenShard {
    fn next(&mut self) -> io::Result<Option<Record>> {
        let rest = &self.data[self.at..];
        if rest.is_empty() {
            return Ok(None);
        }
        let bad = || io::Error::from(io::ErrorKind::InvalidData);
        let tab = memchr(b'\t', rest).ok_or_else(bad)?;
        let second = tab + 1 + memchr(b'\t', &rest[tab + 1..]).ok_or_else(bad)?;
        let text = &rest[second + 1..];
        let length = memchr(b'\n', text).unwrap_or(text.len());
        std::str::from_utf8(&text[..length]).map_err(io::Error::other)?;
        self.at += second + length + 2;
        Ok(Some(Record {
            id: number(&rest[..tab])?,
            label: number(&rest[tab + 1..second])? as u16,
            length: length as u16,
        }))
    }
}

struct ShardReader<'a> {
    paths: std::slice::Iter<'a, String>,
    open: Vec<OpenShard>,
    spare: Vec<Vec<u8>>,
    turn: usize,
}

impl ShardReader<'_> {
    fn open_next(&mut self) -> io::Result<()> {
        while self.open.len() < OPEN_SHARDS {
            let Some(path) = self.paths.next() else {
                break;
            };
            let mut data = self.spare.pop().unwrap_or_default();
            data.clear();
            File::open(path)?.read_to_end(&mut data)?;
            self.open.push(OpenShard { data, at: 0 });
        }
        Ok(())
    }

    fn next(&mut self) -> io::Result<Option<Record>> {
        while !self.open.is_empty() {
            if self.turn >= self.open.len() {
                self.turn = 0;
            }
            if let Some(record) = self.open[self.turn].next()? {
                self.turn += 1;
                return Ok(Some(record));
            }
            let done = self.open.remove(self.turn);
            self.spare.push(done.data);
            self.open_next()?;
        }
        Ok(None)
    }
}

#[derive(Default)]
struct Totals {
    records: usize,
    batches: usize,
    padded: usize,
    moved: usize,
    checksum: u64,
    /// The batch so far: its records, their lengths and the longest one.
    count: usize,
    length: usize,
    longest: usize,
}

impl Totals {
    fn add(&mut self, record: Record, epoch_start: usize) {
        self.moved += (self.records - epoch_start).abs_diff(record.id as usize);
        self.checksum =
            (self.checksum * 31 + record.id as u64 * 10 + record.label as u64) % 1000000007;
        self.records += 1;
        self.count += 1;
        self.length += record.length as usize;
        self.longest = self.longest.max(record.length as usize);
        if self.count == BATCH {
            self.end_batch();
        }
    }

    fn end_batch(&mut self) {
        if self.count > 0 {
            self.padded += self.longest * self.count - self.length;
            self.batches += 1;
            (self.count, self.length, self.longest) = (0, 0, 0);
        }
    }
}

fn run_epoch(
    paths: &[String],
    epoch: usize,
    capacity: usize,
    totals: &mut Totals,
) -> io::Result<()> {
    let mut rng = Rng {
        state: 304 + epoch as u64 * 7919,
    };
    let mut order = paths.to_vec();
    for i in (1..order.len()).rev() {
        order.swap(i, rng.next() % (i + 1));
    }
    let epoch_start = totals.records;
    let mut reader = ShardReader {
        paths: order.iter(),
        open: Vec::new(),
        spare: Vec::new(),
        turn: 0,
    };
    reader.open_next()?;
    let mut buffer: Vec<Record> = Vec::with_capacity(capacity);
    while let Some(record) = reader.next()? {
        if buffer.len() < capacity {
            buffer.push(record);
        } else {
            let place = rng.next() % capacity;
            totals.add(std::mem::replace(&mut buffer[place], record), epoch_start);
        }
    }
    while !buffer.is_empty() {
        let place = rng.next() % buffer.len();
        totals.add(buffer.swap_remove(place), epoch_start);
    }
    totals.end_batch();
    Ok(())
}

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let numbers: Vec<usize> = args[2..].iter().map(|arg| arg.parse().unwrap()).collect();
    let (shards, epochs, capacity) = (numbers[0], numbers[1], numbers[2]);
    write_shards(&args[1], shards, &mut Rng { state: 304 })?;
    let paths: Vec<String> = (0..shards)
        .map(|number| shard_path(&args[1], number))
        .collect();
    let mut totals = Totals::default();
    for epoch in 0..epochs {
        run_epoch(&paths, epoch, capacity, &mut totals)?;
    }
    println!(
        "shuffle_buffer records={} batches={} padded={} moved={} checksum={}",
        totals.records,
        totals.batches,
        totals.padded,
        totals.moved / totals.records,
        totals.checksum
    );
    Ok(())
}

//! Streams text records from many shard files in shuffled order, with a bounded buffer.
//!
//! Each epoch visits the shards in a new order and reads a few of them in turn, as
//! tf.data and Hugging Face datasets do for data that does not fit in memory.
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Lines, Write};

const SHARD_RECORDS: usize = 1000;
const OPEN_SHARDS: usize = 4;
const BATCH: usize = 32;
const WORDS: [&str; 12] = [
    "loss", "model", "a", "gradient", "the", "of", "token", "batch", "weights", "is", "learning",
    "to",
];

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state as usize
    }
}

struct Record {
    id: usize,
    label: usize,
    text: String,
}

fn shard_path(directory: &str, number: usize) -> String {
    format!("{directory}/part-{number:05}.tsv")
}

fn write_shards(directory: &str, shards: usize, rng: &mut Rng) -> io::Result<()> {
    for number in 0..shards {
        let mut file = BufWriter::new(File::create(shard_path(directory, number))?);
        for place in 0..SHARD_RECORDS {
            let words: Vec<&str> = (0..3 + rng.next() % 12)
                .map(|_| WORDS[rng.next() % 12])
                .collect();
            let id = number * SHARD_RECORDS + place;
            writeln!(file, "{id}\t{}\t{}", rng.next() % 10, words.join(" "))?;
        }
        file.flush()?;
    }
    Ok(())
}

fn parse_record(line: &str) -> io::Result<Record> {
    let fields: Vec<&str> = line.split('\t').collect();
    let [id, label, text] = fields[..] else {
        return Err(io::ErrorKind::InvalidData.into());
    };
    Ok(Record {
        id: id.parse().map_err(io::Error::other)?,
        label: label.parse().map_err(io::Error::other)?,
        text: text.to_string(),
    })
}

/// Takes one record from each open shard in turn, and opens the next shard when one ends.
struct ShardReader {
    paths: Vec<String>,
    next_path: usize,
    files: Vec<Lines<BufReader<File>>>,
    turn: usize,
}

impl ShardReader {
    fn next(&mut self) -> io::Result<Option<Record>> {
        loop {
            while self.files.len() < OPEN_SHARDS && self.next_path < self.paths.len() {
                let file = File::open(&self.paths[self.next_path])?;
                self.files.push(BufReader::new(file).lines());
                self.next_path += 1;
            }
            if self.files.is_empty() {
                return Ok(None);
            }
            if self.turn >= self.files.len() {
                self.turn = 0;
            }
            match self.files[self.turn].next() {
                None => {
                    self.files.remove(self.turn);
                }
                Some(line) => {
                    self.turn += 1;
                    return parse_record(&line?).map(Some);
                }
            }
        }
    }
}

/// Keeps up to `capacity` records and gives back a random one for each new one.
struct ShuffleBuffer {
    capacity: usize,
    records: Vec<Record>,
    rng: Rng,
}

impl ShuffleBuffer {
    fn push(&mut self, record: Record) -> Option<Record> {
        if self.records.len() < self.capacity {
            self.records.push(record);
            return None;
        }
        let place = self.rng.next() % self.records.len();
        Some(std::mem::replace(&mut self.records[place], record))
    }

    /// Empties the buffer in random order once the input has ended.
    fn drain(&mut self) -> Option<Record> {
        if self.records.is_empty() {
            return None;
        }
        let place = self.rng.next() % self.records.len();
        Some(self.records.swap_remove(place))
    }
}

#[derive(Default)]
struct Totals {
    records: usize,
    batches: usize,
    padded: usize,
    moved: usize,
    checksum: usize,
}

impl Totals {
    fn add(&mut self, batch: &[Record], epoch_start: usize) {
        let longest = batch.iter().map(|record| record.text.len()).max().unwrap();
        for record in batch {
            self.moved += (self.records - epoch_start).abs_diff(record.id);
            self.checksum = (self.checksum * 31 + record.id * 10 + record.label) % 1000000007;
            self.records += 1;
        }
        self.padded += batch
            .iter()
            .map(|record| longest - record.text.len())
            .sum::<usize>();
        self.batches += 1;
    }
}

fn run_epoch(paths: &[String], epoch: i64, capacity: usize, totals: &mut Totals) -> io::Result<()> {
    let mut rng = Rng {
        state: 304 + epoch * 7919,
    };
    let mut order = paths.to_vec();
    for i in (1..order.len()).rev() {
        order.swap(i, rng.next() % (i + 1));
    }
    let epoch_start = totals.records;
    let mut reader = ShardReader {
        paths: order,
        next_path: 0,
        files: Vec::new(),
        turn: 0,
    };
    let mut buffer = ShuffleBuffer {
        capacity,
        records: Vec::new(),
        rng,
    };
    let mut batch = Vec::new();
    let mut take = |record: Record, totals: &mut Totals| {
        batch.push(record);
        if batch.len() == BATCH {
            totals.add(&batch, epoch_start);
            batch.clear();
        }
    };
    while let Some(record) = reader.next()? {
        if let Some(picked) = buffer.push(record) {
            take(picked, totals);
        }
    }
    while let Some(picked) = buffer.drain() {
        take(picked, totals);
    }
    if !batch.is_empty() {
        totals.add(&batch, epoch_start);
    }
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
        run_epoch(&paths, epoch as i64, capacity, &mut totals)?;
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

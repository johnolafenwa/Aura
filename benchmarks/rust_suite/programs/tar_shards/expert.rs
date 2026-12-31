//! Packs training samples into tar shards and streams them back, in the WebDataset layout.
//!
//! Builds and reads each shard in one reused buffer, with the ustar headers written here.
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::fs;
use std::fs::File;
use std::io::{self, Read};
use std::time::Instant;

const SHARD_SAMPLES: usize = 500;
const CLASSES: usize = 100;
const NOUNS: [&str; 8] = [
    "cat", "harbour", "bicycle", "tree", "bridge", "teapot", "mountain", "violin",
];
const PLACES: [&str; 6] = [
    "at night",
    "in the snow",
    "by a river",
    "on a table",
    "in fog",
    "under a \"sale\" sign",
];

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

#[derive(Serialize, Deserialize)]
struct Metadata<'a> {
    #[serde(borrow)]
    caption: Cow<'a, str>,
    height: usize,
    width: usize,
}

struct Sample {
    key: String,
    image: Vec<u8>,
    metadata: Metadata<'static>,
    label: usize,
}

fn make_sample(number: usize, rng: &mut Rng) -> Sample {
    let noun = NOUNS[rng.next() as usize % 8];
    let place = PLACES[rng.next() as usize % 6];
    let height = 16 + rng.next() as usize % 40;
    let width = 16 + rng.next() as usize % 40;
    Sample {
        key: format!("{number:09}"),
        image: (0..height * width * 3)
            .map(|_| (rng.next() >> 9) as u8)
            .collect(),
        metadata: Metadata {
            caption: format!("a {noun} {place}").into(),
            height,
            width,
        },
        label: rng.next() as usize % CLASSES,
    }
}

fn shard_path(directory: &str, number: usize) -> String {
    format!("{directory}/train-{number:06}.tar")
}

const BLOCK: usize = 512;

/// A header that is the same for every file but for its name, size and checksum.
fn plain_header() -> [u8; BLOCK] {
    let mut header = [0; BLOCK];
    header[100..107].copy_from_slice(b"0000644");
    header[108..115].copy_from_slice(b"0000000");
    header[116..123].copy_from_slice(b"0000000");
    header[136..147].copy_from_slice(b"00000000000");
    header[148..156].fill(b' ');
    header[156] = b'0';
    header[257..265].copy_from_slice(b"ustar\x0000");
    header
}

fn write_octal(field: &mut [u8], mut value: usize) {
    for digit in field.iter_mut().rev() {
        *digit = b'0' + (value & 7) as u8;
        value >>= 3;
    }
}

struct ShardBuilder {
    data: Vec<u8>,
    header: [u8; BLOCK],
}

impl ShardBuilder {
    /// Adds a file whose content the caller appends, then fills in its header.
    fn add(
        &mut self,
        key: &str,
        kind: &str,
        content: impl FnOnce(&mut Vec<u8>) -> io::Result<()>,
    ) -> io::Result<()> {
        let start = self.data.len();
        self.data.extend_from_slice(&self.header);
        content(&mut self.data)?;
        let size = self.data.len() - start - BLOCK;
        self.data.resize(self.data.len().next_multiple_of(BLOCK), 0);
        let header = &mut self.data[start..start + BLOCK];
        header[..key.len()].copy_from_slice(key.as_bytes());
        header[key.len()] = b'.';
        header[key.len() + 1..key.len() + 1 + kind.len()].copy_from_slice(kind.as_bytes());
        write_octal(&mut header[124..135], size);
        let sum = header.iter().map(|&byte| byte as usize).sum();
        write_octal(&mut header[148..154], sum);
        header[154] = 0;
        Ok(())
    }
}

fn write_shards(directory: &str, samples: &[Sample]) -> io::Result<usize> {
    let mut shards = 0;
    let mut shard = ShardBuilder {
        data: Vec::new(),
        header: plain_header(),
    };
    for part in samples.chunks(SHARD_SAMPLES) {
        shard.data.clear();
        for sample in part {
            shard.add(&sample.key, "cls", |data| {
                data.extend_from_slice(itoa::Buffer::new().format(sample.label).as_bytes());
                Ok(())
            })?;
            shard.add(&sample.key, "json", |data| {
                Ok(serde_json::to_writer(data, &sample.metadata)?)
            })?;
            shard.add(&sample.key, "rgb", |data| {
                data.extend_from_slice(&sample.image);
                Ok(())
            })?;
        }
        shard.data.resize(shard.data.len() + 2 * BLOCK, 0);
        fs::write(shard_path(directory, shards), &shard.data)?;
        shards += 1;
    }
    Ok(shards)
}

struct Totals {
    samples: usize,
    files: usize,
    bytes: usize,
    checksum: usize,
    label_counts: [usize; CLASSES],
}

/// The files of one sample.
#[derive(Default)]
struct Files<'a> {
    label: Option<&'a [u8]>,
    metadata: Option<&'a [u8]>,
    image: Option<&'a [u8]>,
}

impl Totals {
    fn add(&mut self, files: &Files) -> io::Result<()> {
        let (Some(label), Some(metadata), Some(image)) = (files.label, files.metadata, files.image)
        else {
            return Err(io::Error::other("a sample lacks a file"));
        };
        self.files += 3;
        let label = label
            .iter()
            .fold(0, |value, digit| value * 10 + (digit - b'0') as usize);
        let metadata: Metadata = serde_json::from_slice(metadata)?;
        assert_eq!(image.len(), metadata.height * metadata.width * 3);
        let sum = image.iter().map(|&byte| byte as u32).sum::<u32>() as usize
            + metadata.caption.chars().count() * 7
            + metadata.width;
        self.bytes += image.len();
        self.checksum = (self.checksum * 31 + sum + label) % 1000000007;
        self.label_counts[label] += 1;
        self.samples += 1;
        Ok(())
    }
}

fn read_shard(path: &str, data: &mut Vec<u8>, totals: &mut Totals) -> io::Result<()> {
    data.clear();
    File::open(path)?.read_to_end(data)?;
    let mut key: &[u8] = b"";
    let mut files = Files::default();
    let mut at = 0;
    while at + BLOCK <= data.len() && data[at] != 0 {
        let header = &data[at..at + BLOCK];
        let end = header[..100]
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(100);
        let dot = header[..end]
            .iter()
            .position(|&byte| byte == b'.')
            .unwrap_or(end);
        let expected = header.iter().map(|&byte| byte as usize).sum::<usize>()
            - header[148..156]
                .iter()
                .map(|&byte| byte as usize)
                .sum::<usize>()
            + 8 * b' ' as usize;
        assert_eq!(read_octal(&header[148..154]), expected);
        let size = read_octal(&header[124..135]);
        let content = &data[at + BLOCK..at + BLOCK + size];
        if header[..dot] != *key {
            if !key.is_empty() {
                totals.add(&files)?;
            }
            files = Files::default();
            key = &header[..dot];
        }
        match &header[dot..end] {
            b".cls" => files.label = Some(content),
            b".json" => files.metadata = Some(content),
            b".rgb" => files.image = Some(content),
            _ => return Err(io::Error::other("an unknown kind of file")),
        }
        at += BLOCK + size.next_multiple_of(BLOCK);
    }
    if !key.is_empty() {
        totals.add(&files)?;
    }
    Ok(())
}

fn read_octal(digits: &[u8]) -> usize {
    digits
        .iter()
        .fold(0, |value, digit| value * 8 + (digit - b'0') as usize)
}

fn main() -> io::Result<()> {
    let directory = std::env::args().nth(1).unwrap();
    let count = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 303 };
    let samples: Vec<Sample> = (0..count)
        .map(|number| make_sample(number, &mut rng))
        .collect();
    let started = Instant::now();
    let shards = write_shards(&directory, &samples)?;
    let mut totals = Totals {
        samples: 0,
        files: 0,
        bytes: 0,
        checksum: 0,
        label_counts: [0; CLASSES],
    };
    let mut buffer = Vec::new();
    for number in 0..shards {
        read_shard(&shard_path(&directory, number), &mut buffer, &mut totals)?;
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    println!(
        "tar_shards samples={} shards={shards} files={} bytes={} top_class={} checksum={}",
        totals.samples,
        totals.files,
        totals.bytes,
        totals.label_counts.iter().max().unwrap(),
        totals.checksum
    );
    Ok(())
}

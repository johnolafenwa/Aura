//! Packs training samples into tar shards and streams them back, in the WebDataset layout.
//!
//! A sample is three files that share a key: an image, its metadata as JSON and its class.
//! Making the samples is not timed as work.
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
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
struct Metadata {
    caption: String,
    height: usize,
    width: usize,
}

struct Sample {
    key: String,
    image: Vec<u8>,
    metadata: Metadata,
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
            caption: format!("a {noun} {place}"),
            height,
            width,
        },
        label: rng.next() as usize % CLASSES,
    }
}

fn shard_path(directory: &str, number: usize) -> String {
    format!("{directory}/train-{number:06}.tar")
}

fn add_file(
    shard: &mut tar::Builder<impl Write>,
    sample: &Sample,
    kind: &str,
    data: &[u8],
) -> io::Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_size(data.len() as u64);
    header.set_mode(0o644);
    shard.append_data(&mut header, format!("{}.{kind}", sample.key), data)
}

fn write_shards(directory: &str, samples: &[Sample]) -> io::Result<usize> {
    let mut shards = 0;
    for part in samples.chunks(SHARD_SAMPLES) {
        let file = File::create(shard_path(directory, shards))?;
        let mut shard = tar::Builder::new(BufWriter::new(file));
        for sample in part {
            add_file(
                &mut shard,
                sample,
                "cls",
                sample.label.to_string().as_bytes(),
            )?;
            let metadata = serde_json::to_vec(&sample.metadata)?;
            add_file(&mut shard, sample, "json", &metadata)?;
            add_file(&mut shard, sample, "rgb", &sample.image)?;
        }
        shard.into_inner()?.flush()?;
        shards += 1;
    }
    Ok(shards)
}

struct Totals {
    samples: usize,
    files: usize,
    bytes: usize,
    checksum: usize,
    label_counts: Vec<usize>,
}

impl Totals {
    /// Uses one sample as a training loop would: every byte and the caption are read.
    fn add(&mut self, files: &HashMap<String, Vec<u8>>) -> io::Result<()> {
        self.files += files.len();
        let label: usize = String::from_utf8_lossy(&files["cls"])
            .parse()
            .map_err(io::Error::other)?;
        let metadata: Metadata = serde_json::from_slice(&files["json"])?;
        let image = &files["rgb"];
        assert_eq!(image.len(), metadata.height * metadata.width * 3);
        let sum = image.iter().map(|&byte| byte as usize).sum::<usize>()
            + metadata.caption.chars().count() * 7
            + metadata.width;
        self.bytes += image.len();
        self.checksum = (self.checksum * 31 + sum + label) % 1000000007;
        self.label_counts[label] += 1;
        self.samples += 1;
        Ok(())
    }
}

/// Files of one sample are next to each other, so a new key ends the sample before it.
fn read_shard(path: &str, totals: &mut Totals) -> io::Result<()> {
    let mut shard = tar::Archive::new(BufReader::new(File::open(path)?));
    let mut key = String::new();
    let mut files: HashMap<String, Vec<u8>> = HashMap::new();
    for entry in shard.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.to_string_lossy().into_owned();
        let (stem, kind) = path.split_once('.').unwrap();
        if stem != key {
            if !files.is_empty() {
                totals.add(&files)?;
            }
            files.clear();
            key = stem.to_string();
        }
        let mut data = Vec::new();
        entry.read_to_end(&mut data)?;
        files.insert(kind.to_string(), data);
    }
    if !files.is_empty() {
        totals.add(&files)?;
    }
    Ok(())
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
        label_counts: vec![0; CLASSES],
    };
    for number in 0..shards {
        read_shard(&shard_path(&directory, number), &mut totals)?;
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

//! Runs every step once on a corpus made from a seed and sums up the results.

use crate::cleaner::{clean, CleanOptions};
use crate::corpus;
use crate::error::Result;
use crate::generator;
use crate::hash::Fnv;
use crate::idfile;
use crate::parallel::{decode_all, encode_all};
use crate::quality;
use crate::session::DEFAULT_TASKS;
use crate::tokfile;
use crate::tokload;
use crate::trainer::{train, TrainOptions};
use std::fs;
use std::path::{Path, PathBuf};

/// The directory of the benchmark's files, and the hash of all it has saved.
struct Files {
    dir: PathBuf,
    hash: Fnv,
}

impl Files {
    fn save(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        self.hash.update(bytes);
        Ok(fs::write(self.dir.join(name), bytes)?)
    }

    fn load(&self, name: &str) -> Result<Vec<u8>> {
        Ok(fs::read(self.dir.join(name))?)
    }
}

/// Every tenth kept document is held out of training.
fn split_held_out(kept: Vec<String>) -> (Vec<String>, Vec<String>) {
    let mut training = Vec::new();
    let mut held_out = Vec::new();
    for (place, text) in kept.into_iter().enumerate() {
        if place % 10 == 9 {
            held_out.push(text);
        } else {
            training.push(text);
        }
    }
    (training, held_out)
}

pub fn run(documents: usize, vocab: usize, dir: &str) -> Result<String> {
    let mut files = Files {
        dir: Path::new(dir).to_path_buf(),
        hash: Fnv::new(),
    };
    let raw = generator::corpus(documents);
    files.save("corpus.jsonl", raw.as_bytes())?;
    let options = CleanOptions {
        min_chars: 20,
        min_letters: 500,
        ..CleanOptions::default()
    };
    let (kept, cleaned) = clean(&corpus::read(raw.as_bytes()), &options);
    files.save("clean.jsonl", corpus::write(&kept).as_bytes())?;
    let (training, held_out) = split_held_out(kept);
    files.save("train.jsonl", corpus::write(&training).as_bytes())?;
    files.save("heldout.jsonl", corpus::write(&held_out).as_bytes())?;

    let options = TrainOptions {
        vocab,
        special: vec!["<|endoftext|>".to_string(), "<|pad|>".to_string()],
        ..TrainOptions::default()
    };
    let trained = train(&training, &options);
    files.save("tokenizer.json", tokfile::write(&trained).as_bytes())?;
    let vocabulary = tokload::load(&files.load("tokenizer.json")?)?;

    let encoded = encode_all(&vocabulary, &training, DEFAULT_TASKS)?.documents;
    let tokens: usize = encoded.iter().map(Vec::len).sum();
    files.save("train.ids", &idfile::write(&encoded, vocabulary.len()))?;
    let stored = idfile::read(&files.load("train.ids")?, vocabulary.len())?;
    let decoded = decode_all(&vocabulary, &stored, DEFAULT_TASKS)?;
    files.save("decoded.jsonl", corpus::write(&decoded).as_bytes())?;
    let roundtrips = decoded
        .iter()
        .zip(&training)
        .filter(|(left, right)| left == right)
        .count();

    let quality = quality::measure(&vocabulary, &held_out, 0, DEFAULT_TASKS)?;
    let mut checksum = Fnv::new();
    for ids in encode_all(&vocabulary, &held_out, DEFAULT_TASKS)?.documents {
        checksum.update(&(ids.len() as u32).to_le_bytes());
        for id in ids {
            checksum.update(&id.to_le_bytes());
        }
    }
    Ok(format!(
        "tokenizer_trainer documents={documents} kept={} vocab={} merges={} tokens={tokens} \
         heldout={} compression={} coverage={} entropy={} roundtrips={roundtrips} files={:016x} \
         checksum={:016x}",
        cleaned.kept,
        trained.tokens.len(),
        trained.merges.len(),
        quality.documents,
        quality.compression,
        quality.coverage,
        quality.entropy,
        files.hash.value(),
        checksum.value(),
    ))
}

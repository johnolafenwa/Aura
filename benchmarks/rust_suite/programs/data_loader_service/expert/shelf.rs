//! Opens shards, and keeps their tokens for the next time. A file is read each
//! time, since it may have changed, but only made into tokens again if it has.

use std::fs::File;
use std::io::Read;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use crate::fault::{fault, Fault};
use crate::manifest::Manifest;
use crate::samples::{Damage, Shard};
use crate::vocabulary::Vocabulary;

/// The most bytes that are kept.
const MOST_BYTES: usize = 512 << 20;

pub struct Shelf {
    /// By dataset and shard.
    kept: Vec<Vec<Mutex<Option<Arc<Shard>>>>>,
    bytes: AtomicUsize,
}

impl Shelf {
    pub fn new(manifests: &[Manifest]) -> Shelf {
        let kept = manifests
            .iter()
            .map(|manifest| manifest.shards.iter().map(|_| Mutex::new(None)).collect());
        Shelf {
            kept: kept.collect(),
            bytes: AtomicUsize::new(0),
        }
    }

    /// Reads a shard and checks it. `buffer` is room for the file.
    pub fn open(
        &self,
        manifests: &[Manifest],
        vocabulary: &Vocabulary,
        dataset: usize,
        shard: usize,
        buffer: &mut Vec<u8>,
    ) -> Result<Arc<Shard>, Damage> {
        read_file(&manifests[dataset], shard, buffer)?;
        let place = &self.kept[dataset][shard];
        let kept = place.lock().unwrap().clone();
        if let Some(kept) = kept.filter(|kept| kept.raw == *buffer) {
            return Ok(kept);
        }
        let read = Arc::new(check(&manifests[dataset], vocabulary, shard, buffer)?);
        let size = read.bytes();
        if self.bytes.fetch_add(size, Ordering::Relaxed) + size <= MOST_BYTES {
            if let Some(old) = place.lock().unwrap().replace(read.clone()) {
                self.bytes.fetch_sub(old.bytes(), Ordering::Relaxed);
            }
        } else {
            self.bytes.fetch_sub(size, Ordering::Relaxed);
        }
        Ok(read)
    }
}

fn read_file(manifest: &Manifest, shard: usize, buffer: &mut Vec<u8>) -> Result<(), Damage> {
    buffer.clear();
    let mut file =
        File::open(manifest.dir.join(&manifest.shards[shard].file)).map_err(|_| "missing")?;
    file.read_to_end(buffer).map_err(|_| "missing")?;
    if buffer.len() as u64 != manifest.shards[shard].bytes {
        return Err("size");
    }
    Ok(())
}

fn check(
    manifest: &Manifest,
    vocabulary: &Vocabulary,
    shard: usize,
    raw: &[u8],
) -> Result<Shard, Damage> {
    let expected = &manifest.shards[shard];
    if crate::hash::crc_hex(raw) != expected.crc32 {
        return Err("checksum");
    }
    let shard = Shard::read(raw, manifest.kind, vocabulary)?;
    if shard.len() as u64 != expected.samples {
        return Err("samples");
    }
    Ok(shard)
}

/// Reads and checks a shard once, without keeping it.
pub fn verify(
    manifest: &Manifest,
    vocabulary: &Vocabulary,
    shard: usize,
    buffer: &mut Vec<u8>,
) -> Result<(), Damage> {
    read_file(manifest, shard, buffer)?;
    check(manifest, vocabulary, shard, buffer).map(drop)
}

pub fn shard_fault(manifest: &Manifest, shard: usize, problem: Damage) -> Fault {
    fault(
        "shard",
        format!("{}: {problem}", manifest.shards[shard].file),
    )
}

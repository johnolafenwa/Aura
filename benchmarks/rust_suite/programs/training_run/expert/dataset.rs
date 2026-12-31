//! Datasets: a vocabulary, shards of tokens, and the index that lists them.

use std::fs;
use std::path::Path;

use crate::corpus::Vocabulary;
use crate::error::{read, write, Error, Result};
use crate::json::{quote, Json};
use crate::random::{fnv, hex};

const HEADER: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Split {
    Train,
    Validation,
}

impl Split {
    fn name(self) -> &'static str {
        match self {
            Split::Train => "train",
            Split::Validation => "validation",
        }
    }
}

/// A shard as the index lists it.
#[derive(Debug)]
struct Entry {
    file: String,
    split: Split,
    documents: u64,
    tokens: u64,
}

#[derive(Debug)]
struct Shard {
    entry: Entry,
    hash: u64,
    tokens: Vec<u16>,
}

#[derive(Debug)]
pub struct Dataset {
    pub vocabulary: Vocabulary,
    shards: Vec<Shard>,
}

/// Writes the dataset of some documents.
pub fn prepare(
    documents: &[String],
    directory: &Path,
    shard_tokens: usize,
    validation: usize,
) -> Result<()> {
    let vocabulary = Vocabulary::of_documents(documents)?;
    fs::create_dir_all(directory).map_err(|_| Error::io(directory))?;
    write(
        &directory.join("vocabulary.json"),
        vocabulary.to_json().as_bytes(),
    )?;
    let mut entries = Vec::new();
    for split in [Split::Train, Split::Validation] {
        let mut lengths = Vec::new();
        let mut tokens = Vec::new();
        let mut count = 0;
        let mut close = |lengths: &mut Vec<u32>, tokens: &mut Vec<u16>| -> Result<()> {
            let file = format!("{}-{count:05}.tok", split.name());
            write(
                &directory.join(&file),
                &shard_bytes(vocabulary.size(), lengths, tokens),
            )?;
            count += 1;
            entries.push(format!(
                "{{\"documents\":{},\"file\":{},\"split\":\"{}\",\"tokens\":{}}}",
                lengths.len(),
                quote(&file),
                split.name(),
                tokens.len()
            ));
            lengths.clear();
            tokens.clear();
            Ok(())
        };
        for (i, document) in documents.iter().enumerate() {
            let is_kept = validation > 0 && i % validation == validation - 1;
            if is_kept != (split == Split::Validation) {
                continue;
            }
            let before = tokens.len();
            tokens.extend(vocabulary.encode(document)?);
            tokens.push(vocabulary.end());
            lengths.push((tokens.len() - before) as u32);
            if tokens.len() >= shard_tokens {
                close(&mut lengths, &mut tokens)?;
            }
        }
        if !lengths.is_empty() {
            close(&mut lengths, &mut tokens)?;
        }
    }
    let index = format!(
        "{{\"shards\":[{}],\"vocabulary\":{}}}",
        entries.join(","),
        vocabulary.size()
    );
    write(&directory.join("index.json"), index.as_bytes())
}

fn shard_bytes(vocabulary: usize, lengths: &[u32], tokens: &[u16]) -> Vec<u8> {
    let mut body = Vec::with_capacity(4 * lengths.len() + 2 * tokens.len());
    body.extend(lengths.iter().flat_map(|length| length.to_le_bytes()));
    body.extend(tokens.iter().flat_map(|token| token.to_le_bytes()));
    let mut data = Vec::with_capacity(HEADER + body.len());
    data.extend(b"TKSH");
    data.extend(1u16.to_le_bytes());
    data.extend(2u16.to_le_bytes());
    data.extend((vocabulary as u32).to_le_bytes());
    data.extend((lengths.len() as u32).to_le_bytes());
    data.extend((tokens.len() as u64).to_le_bytes());
    data.extend(fnv(&body).to_le_bytes());
    data.extend(body);
    data
}

fn read_index(data: &[u8]) -> Option<(Vec<Entry>, usize)> {
    let value = Json::parse(std::str::from_utf8(data).ok()?)?;
    let fields = value.as_object().filter(|fields| fields.len() == 2)?;
    let size = fields.get("vocabulary")?.as_count()? as usize;
    let mut entries = Vec::new();
    for item in fields.get("shards")?.as_list()? {
        let item = item.as_object().filter(|item| item.len() == 4)?;
        entries.push(Entry {
            file: item.get("file")?.as_text()?.to_string(),
            split: match item.get("split")?.as_text()? {
                "train" => Split::Train,
                "validation" => Split::Validation,
                _ => return None,
            },
            documents: item.get("documents")?.as_count()?,
            tokens: item.get("tokens")?.as_count()?,
        });
    }
    (1..=Vocabulary::LARGEST)
        .contains(&size)
        .then_some((entries, size))
}

fn read_shard(directory: &Path, entry: Entry, vocabulary: usize) -> Result<Shard> {
    let data = read(&directory.join(&entry.file))?;
    let file = entry.file.rsplit('/').next().unwrap_or_default();
    let test = |is_good: bool, reason: &str| {
        if is_good {
            Ok(())
        } else {
            Err(Error::new("shard", format!("{file}: {reason}")))
        }
    };
    test(data.len() >= HEADER, "short")?;
    let (header, body) = data.split_at(HEADER);
    let u16_at = |at: usize| u16::from_le_bytes([header[at], header[at + 1]]);
    let u32_at = |at: usize| u32::from_le_bytes(header[at..at + 4].try_into().unwrap());
    let u64_at = |at: usize| u64::from_le_bytes(header[at..at + 8].try_into().unwrap());
    test(&header[..4] == b"TKSH", "magic")?;
    test(u16_at(4) == 1 && u16_at(6) == 2, "version")?;
    let (size, documents, count, hash) = (u32_at(8), u32_at(12), u64_at(16), u64_at(24));
    let expected = 4 * u128::from(documents) + 2 * u128::from(count);
    test(body.len() as u128 == expected, "length")?;
    test(fnv(body) == hash, "hash")?;
    let (lengths, tokens) = body.split_at(4 * documents as usize);
    let lengths = lengths
        .chunks_exact(4)
        .map(|bytes| u32::from_le_bytes(bytes.try_into().unwrap()));
    let is_good =
        lengths.clone().all(|length| length > 0) && lengths.map(u64::from).sum::<u64>() == count;
    test(is_good, "documents")?;
    test(size as usize == vocabulary, "vocabulary")?;
    let tokens: Vec<u16> = tokens
        .chunks_exact(2)
        .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
        .collect();
    test(
        tokens.iter().all(|&token| usize::from(token) < vocabulary),
        "token",
    )?;
    test(
        u64::from(documents) == entry.documents && count == entry.tokens,
        "counts",
    )?;
    Ok(Shard {
        entry,
        hash,
        tokens,
    })
}

impl Dataset {
    pub fn open(directory: &Path) -> Result<Dataset> {
        let (entries, size) = read_index(&read(&directory.join("index.json"))?)
            .ok_or_else(|| Error::plain("index"))?;
        let vocabulary = Vocabulary::from_json(&read(&directory.join("vocabulary.json"))?, size)
            .ok_or_else(|| Error::plain("vocabulary"))?;
        let shards = entries
            .into_iter()
            .map(|entry| read_shard(directory, entry, size))
            .collect::<Result<_>>()?;
        Ok(Dataset { vocabulary, shards })
    }

    /// The tokens of each shard of a split.
    pub fn tokens(&self, split: Split) -> Vec<&[u16]> {
        let shards = self
            .shards
            .iter()
            .filter(|shard| shard.entry.split == split);
        shards.map(|shard| shard.tokens.as_slice()).collect()
    }

    /// The lines that describe the dataset.
    pub fn lines(&self) -> Vec<String> {
        let total = |split| {
            let entries = || {
                self.shards
                    .iter()
                    .map(|shard| &shard.entry)
                    .filter(|entry| entry.split == split)
            };
            let documents: u64 = entries().map(|entry| entry.documents).sum();
            let tokens: u64 = entries().map(|entry| entry.tokens).sum();
            format!("{documents}/{tokens}")
        };
        let mut lines = vec![format!(
            "vocabulary={} train={} validation={}",
            self.vocabulary.size(),
            total(Split::Train),
            total(Split::Validation)
        )];
        lines.extend(self.shards.iter().map(|Shard { entry, hash, .. }| {
            format!(
                "{} documents={} tokens={} hash={}",
                entry.file,
                entry.documents,
                entry.tokens,
                hex(*hash)
            )
        }));
        lines
    }
}

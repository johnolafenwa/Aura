//! Writes datasets: shards in each layout, and their manifest.

use std::path::Path;

use crate::fault::{fault, Result};
use crate::hash::crc_hex;
use crate::json::object;
use crate::manifest::{self, Kind, Shard};
use crate::samples::{encode, lines, read, write_tokens, Content, Sample};
use crate::tar;
use crate::vocabulary::Vocabulary;

/// What the files of a shard hold. Tokens need a vocabulary.
pub enum Layout {
    Jsonl,
    Tar,
    Tok(Vocabulary),
}

pub struct Written {
    pub shards: usize,
    pub samples: usize,
    pub manifest: String,
}

pub fn write_file(dir: &Path, file: &str, data: &[u8]) -> Result<()> {
    std::fs::write(dir.join(file), data).map_err(|_| fault("io", file))
}

/// Writes the lines of a `jsonl` source as a dataset with `size` samples in each shard.
pub fn write(
    dir: &Path,
    name: &str,
    layout: &Layout,
    size: usize,
    source: &str,
    data: &[u8],
) -> Result<Written> {
    let samples = read(data, Kind::Jsonl, 0)
        .map_err(|problem| fault("shard", format!("{source}: {problem}")))?;
    if samples.is_empty() {
        return Err(fault("shard", format!("{source}: samples")));
    }
    let (kind, extension) = match layout {
        Layout::Jsonl => (Kind::Jsonl, "jsonl"),
        Layout::Tar | Layout::Tok(_) => (Kind::Tar, "tar"),
    };
    let lines: Vec<&[u8]> = lines(data).collect();
    let mut shards = Vec::new();
    for (i, (samples, lines)) in samples.chunks(size).zip(lines.chunks(size)).enumerate() {
        let data = match layout {
            Layout::Jsonl => lines
                .iter()
                .flat_map(|line| [*line, b"\n"])
                .collect::<Vec<_>>()
                .concat(),
            Layout::Tar => archive(samples, None),
            Layout::Tok(vocabulary) => archive(samples, Some(vocabulary)),
        };
        let file = format!("{name}-{i:05}.{extension}");
        write_file(dir, &file, &data)?;
        shards.push(Shard {
            file,
            bytes: data.len() as u64,
            crc32: crc_hex(&data),
            samples: samples.len() as u64,
        });
    }
    let count = shards.len();
    let manifest = manifest::write(name, kind, shards);
    write_file(dir, &format!("{name}.json"), manifest.as_bytes())?;
    Ok(Written {
        shards: count,
        samples: samples.len(),
        manifest,
    })
}

/// A tar file with the text of samples, or with their tokens.
fn archive(samples: &[Sample], vocabulary: Option<&Vocabulary>) -> Vec<u8> {
    let mut out = Vec::new();
    for sample in samples {
        let key = file_key(&sample.key);
        let Content::Text { prompt, text } = &sample.content else {
            continue;
        };
        if let Some(vocabulary) = vocabulary {
            let tokens = encode(prompt.as_deref(), text, vocabulary);
            tar::write_file(&format!("{key}.tok"), &write_tokens(&tokens), &mut out);
            continue;
        }
        tar::write_file(&format!("{key}.txt"), text.as_bytes(), &mut out);
        if let Some(prompt) = prompt {
            let fields = object([("prompt", prompt.as_str().into())]).to_json();
            tar::write_file(&format!("{key}.json"), fields.as_bytes(), &mut out);
        }
    }
    tar::write_end(&mut out);
    out
}

fn file_key(key: &str) -> String {
    let good = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_';
    key.bytes()
        .map(|byte| if good(byte) { byte as char } else { '_' })
        .collect()
}

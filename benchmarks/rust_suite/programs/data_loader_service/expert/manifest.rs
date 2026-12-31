//! Manifests: which shards a dataset has.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::fault::{fault, Result};
use crate::hash::hash_hex;
use crate::json::{self, object, Object, Value};

const FORMAT: &str = "shards-1";
const MOST: i64 = 1 << 40;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Jsonl,
    Tar,
}

impl Kind {
    pub fn parse(name: &str) -> Option<Kind> {
        match name {
            "jsonl" => Some(Kind::Jsonl),
            "tar" => Some(Kind::Tar),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::Jsonl => "jsonl",
            Kind::Tar => "tar",
        }
    }
}

pub struct Shard {
    pub file: String,
    pub bytes: u64,
    pub crc32: String,
    pub samples: u64,
}

pub struct Manifest {
    pub name: String,
    pub kind: Kind,
    pub shards: Vec<Shard>,
    pub samples: u64,
    /// The directory that the files of the shards are relative to.
    pub dir: PathBuf,
    pub hash: String,
}

/// Whether a name from a file may be used as a path.
pub fn is_path(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('/') && name.split('/').all(|part| part != "..")
}

impl Manifest {
    pub fn load(dir: &Path, file: &str) -> Result<Manifest> {
        let path = dir.join(file);
        let data = std::fs::read(&path).map_err(|_| fault("io", file))?;
        let fields = json::parse_object(&data).ok_or_else(|| fault("json", file))?;
        let dir = path.parent().unwrap_or(dir).to_path_buf();
        Self::from_fields(&fields, dir, hash_hex(&data))
            .map_err(|place| fault("manifest", format!("{file}: {place}")))
    }

    /// The manifest, or the place of the first wrong field.
    fn from_fields(
        fields: &Object,
        dir: PathBuf,
        hash: String,
    ) -> std::result::Result<Manifest, String> {
        let text = |field: &str| fields.get(field).and_then(Value::text);
        text("format")
            .filter(|format| *format == FORMAT)
            .ok_or("format")?;
        let name = text("name")
            .filter(|name| !name.is_empty())
            .ok_or("name")?
            .to_string();
        let kind = text("kind").and_then(Kind::parse).ok_or("kind")?;
        let list = fields
            .get("shards")
            .and_then(Value::list)
            .filter(|list| !list.is_empty())
            .ok_or("shards")?;
        let mut files = HashSet::new();
        let mut shards = Vec::with_capacity(list.len());
        for (i, item) in list.iter().enumerate() {
            let shard = item.object().ok_or_else(|| format!("shards[{i}]"))?;
            let wrong = |field: &str| format!("shards[{i}].{field}");
            let count = |field: &str| {
                let number = shard
                    .get(field)
                    .and_then(Value::whole)
                    .filter(|number| (0..=MOST).contains(number));
                number
                    .map(|number| number as u64)
                    .ok_or_else(|| wrong(field))
            };
            let file = shard
                .get("file")
                .and_then(Value::text)
                .filter(|file| is_path(file) && files.insert(*file));
            let file = file.ok_or_else(|| wrong("file"))?.to_string();
            let bytes = count("bytes")?;
            let crc32 = shard
                .get("crc32")
                .and_then(Value::text)
                .filter(|text| is_checksum(text));
            let crc32 = crc32.ok_or_else(|| wrong("crc32"))?.to_string();
            shards.push(Shard {
                file,
                bytes,
                crc32,
                samples: count("samples")?,
            });
        }
        let samples = shards.iter().map(|shard| shard.samples).sum::<u64>();
        fields
            .get("samples")
            .and_then(Value::whole)
            .filter(|&total| total == samples as i64)
            .ok_or("samples")?;
        Ok(Manifest {
            name,
            kind,
            shards,
            samples,
            dir,
            hash,
        })
    }
}

fn is_checksum(text: &str) -> bool {
    text.len() == 8
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// The text of a manifest file.
pub fn write(name: &str, kind: Kind, shards: Vec<Shard>) -> String {
    let samples: u64 = shards.iter().map(|shard| shard.samples).sum();
    let shards: Vec<Value> = shards
        .into_iter()
        .map(|shard| {
            object([
                ("bytes", shard.bytes.into()),
                ("crc32", shard.crc32.into()),
                ("file", shard.file.into()),
                ("samples", shard.samples.into()),
            ])
        })
        .collect();
    let manifest = object([
        ("format", FORMAT.into()),
        ("kind", kind.name().into()),
        ("name", name.into()),
        ("samples", samples.into()),
        ("shards", shards.into()),
    ]);
    manifest.to_json() + "\n"
}

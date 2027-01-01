//! Writes datasets: shards in each layout, and their manifest.

use std::fmt::Write;
use std::path::Path;

use crate::fault::{fault, Result};
use crate::hash::crc_hex;
use crate::json::write_text;
use crate::manifest::{self, Kind, Shard};
use crate::samples::{self, encode, write_tokens, Key, Sink};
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

/// Puts samples together to a shard.
pub struct Builder<'a> {
    layout: &'a Layout,
    data: Vec<u8>,
    count: u64,
    /// Room for the parts of a sample.
    file_name: String,
    tokens: Vec<u16>,
    file: Vec<u8>,
}

impl<'a> Builder<'a> {
    pub fn new(layout: &'a Layout) -> Self {
        let (data, file_name, tokens, file) = (Vec::new(), String::new(), Vec::new(), Vec::new());
        Builder {
            layout,
            data,
            count: 0,
            file_name,
            tokens,
            file,
        }
    }

    /// Adds a sample. `line` is its line in a `jsonl` source, or empty.
    pub fn add(&mut self, key: Key, prompt: Option<&str>, text: &str, line: &[u8]) {
        self.count += 1;
        match self.layout {
            Layout::Jsonl if line.is_empty() => write_line(&key, prompt, text, &mut self.data),
            Layout::Jsonl => {
                self.data.extend_from_slice(line);
                self.data.push(b'\n');
            }
            Layout::Tar => {
                self.set_name(&key, ".txt");
                tar::write_file(&self.file_name, text.as_bytes(), &mut self.data);
                if let Some(prompt) = prompt {
                    self.set_name(&key, ".json");
                    let mut fields = b"{\"prompt\":".to_vec();
                    write_text(prompt, &mut fields);
                    fields.push(b'}');
                    tar::write_file(&self.file_name, &fields, &mut self.data);
                }
            }
            Layout::Tok(vocabulary) => {
                self.set_name(&key, ".tok");
                self.tokens.clear();
                let prompt = encode(prompt, text, vocabulary, &mut self.tokens);
                self.file.clear();
                write_tokens(prompt, &self.tokens, &mut self.file);
                tar::write_file(&self.file_name, &self.file, &mut self.data);
            }
        }
    }

    fn set_name(&mut self, key: &Key, extension: &str) {
        self.file_name.clear();
        match key {
            Key::Text(key) => {
                let good = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_';
                self.file_name.extend(
                    key.bytes()
                        .map(|byte| if good(byte) { byte as char } else { '_' }),
                );
            }
            Key::Line(number) => write!(self.file_name, "{number}").unwrap(),
        }
        self.file_name.push_str(extension);
    }

    /// Writes the shard with a number, and starts the next one.
    pub fn write(&mut self, dir: &Path, name: &str, number: usize) -> Result<Shard> {
        if !matches!(self.layout, Layout::Jsonl) {
            tar::write_end(&mut self.data);
        }
        let file = format!("{name}-{number:05}.{}", self.layout.kind().name());
        write_file(dir, &file, &self.data)?;
        let (bytes, crc32) = (self.data.len() as u64, crc_hex(&self.data));
        self.data.clear();
        Ok(Shard {
            file,
            bytes,
            crc32,
            samples: std::mem::take(&mut self.count),
        })
    }
}

impl Layout {
    pub fn kind(&self) -> Kind {
        match self {
            Layout::Jsonl => Kind::Jsonl,
            Layout::Tar | Layout::Tok(_) => Kind::Tar,
        }
    }
}

/// Writes the manifest of shards that are written already.
pub fn write_manifest(
    dir: &Path,
    name: &str,
    layout: &Layout,
    shards: Vec<Shard>,
) -> Result<Written> {
    let (count, samples) = (
        shards.len(),
        shards.iter().map(|shard| shard.samples as usize).sum(),
    );
    let manifest = manifest::write(name, layout.kind(), shards);
    write_file(dir, &format!("{name}.json"), manifest.as_bytes())?;
    Ok(Written {
        shards: count,
        samples,
        manifest,
    })
}

/// Takes samples and writes a shard for each `size` of them.
struct Splitter<'a> {
    dir: &'a Path,
    name: &'a str,
    size: u64,
    builder: Builder<'a>,
    /// The shards so far, or the first fault. Nothing is written after it.
    shards: Result<Vec<Shard>>,
}

impl Splitter<'_> {
    fn close(&mut self) {
        if let Ok(shards) = &mut self.shards {
            match self.builder.write(self.dir, self.name, shards.len()) {
                Ok(shard) => shards.push(shard),
                Err(fault) => self.shards = Err(fault),
            }
        }
    }
}

impl Sink for Splitter<'_> {
    fn text(&mut self, key: Key, prompt: Option<&str>, text: &str, line: &[u8]) {
        self.builder.add(key, prompt, text, line);
        if self.builder.count == self.size {
            self.close();
        }
    }

    fn tokens(&mut self, _: &str, _: usize, _: &[u16]) {}
}

fn write_line(key: &Key, prompt: Option<&str>, text: &str, out: &mut Vec<u8>) {
    out.extend_from_slice(b"{\"id\":");
    match key {
        Key::Text(key) => write_text(key, out),
        Key::Line(number) => write_text(&number.to_string(), out),
    }
    if let Some(prompt) = prompt {
        out.extend_from_slice(b",\"prompt\":");
        write_text(prompt, out);
    }
    out.extend_from_slice(b",\"text\":");
    write_text(text, out);
    out.extend_from_slice(b"}\n");
}

/// Only counts samples.
struct Counter(usize);

impl Sink for Counter {
    fn text(&mut self, _: Key, _: Option<&str>, _: &str, _: &[u8]) {
        self.0 += 1;
    }

    fn tokens(&mut self, _: &str, _: usize, _: &[u16]) {}
}

/// Writes the lines of a `jsonl` source as a dataset with `size` samples in each shard.
pub fn write(
    dir: &Path,
    name: &str,
    layout: &Layout,
    size: u64,
    source: &str,
    data: &[u8],
) -> Result<Written> {
    let problem = |problem: &str| fault("shard", format!("{source}: {problem}"));
    // The whole source is checked before anything is written.
    let mut counter = Counter(0);
    samples::read(data, Kind::Jsonl, 0, &mut counter).map_err(problem)?;
    if counter.0 == 0 {
        return Err(problem("samples"));
    }
    let mut splitter = Splitter {
        dir,
        name,
        size,
        builder: Builder::new(layout),
        shards: Ok(Vec::new()),
    };
    samples::read(data, Kind::Jsonl, 0, &mut splitter).map_err(problem)?;
    if splitter.builder.count > 0 {
        splitter.close();
    }
    write_manifest(dir, name, layout, splitter.shards?)
}

//! The samples of a shard, in each of its formats. They become tokens in small
//! chunks when they are read, and stay tokens for the next time.

use std::fmt;
use std::sync::{Arc, OnceLock};

use crate::json::{self, Found, Value};
use crate::manifest::Kind;
use crate::tar;
use crate::vocabulary::Vocabulary;

const TOKEN_MAGIC: &[u8] = b"TOK1";

pub type Damage = &'static str;

/// The key of a sample.
pub enum Key<'a> {
    Text(&'a str),
    /// The number of its line.
    Line(usize),
}

impl fmt::Display for Key<'_> {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Key::Text(text) => out.write_str(text),
            Key::Line(number) => write!(out, "{number}"),
        }
    }
}

/// What takes the samples of a shard, in their order.
pub trait Sink {
    fn text(&mut self, key: Key, prompt: Option<&str>, text: &str, line: &[u8]);
    /// Tokens of which the first `prompt` are the prompt.
    fn tokens(&mut self, key: &str, prompt: usize, tokens: &[u16]);
}

/// How many samples become tokens at once, when the first of them is read.
const CHUNK: usize = 32;

/// Where a sample is in the tokens of its chunk.
#[derive(Clone, Copy)]
pub struct Entry {
    pub start: usize,
    /// With the end token.
    pub size: u32,
    /// How many of the tokens belong to the prompt.
    pub prompt: u32,
}

/// Neighbouring samples as tokens.
#[derive(Default)]
pub struct Chunk {
    pub tokens: Vec<u16>,
    entries: Vec<Entry>,
}

/// A sample as it stands in its shard.
enum Part {
    /// The end of the prompt and of the text in `Shard::text`. They start where the last part ended.
    Text(usize, usize),
    /// How many tokens in `Shard::ready` are the prompt, and where they end.
    Tokens(usize, usize),
}

/// All samples of a shard.
pub struct Shard {
    /// The bytes that they were made of.
    pub raw: Vec<u8>,
    text: String,
    ready: Vec<u16>,
    parts: Vec<Part>,
    /// Where each chunk starts in `text` and `ready`.
    starts: Vec<(usize, usize)>,
    chunks: Vec<OnceLock<Arc<Chunk>>>,
}

impl Shard {
    pub fn read(raw: &[u8], kind: Kind, vocabulary: &Vocabulary) -> Result<Shard, Damage> {
        let (raw_copy, ready, parts) = (raw.to_vec(), Vec::new(), Vec::new());
        let text = String::with_capacity(raw.len());
        let (starts, chunks) = (Vec::new(), Vec::new());
        let mut shard = Shard {
            raw: raw_copy,
            text,
            ready,
            parts,
            starts,
            chunks,
        };
        read(raw, kind, vocabulary.len(), &mut shard)?;
        shard.chunks.resize_with(shard.starts.len(), OnceLock::new);
        Ok(shard)
    }

    /// The number of samples.
    pub fn len(&self) -> usize {
        self.parts.len()
    }

    /// About how much room the shard takes once all samples are tokens.
    pub fn bytes(&self) -> usize {
        self.raw.len()
            + 2 * self.text.len()
            + 4 * self.ready.len()
            + self.parts.len() * size_of::<Part>()
    }

    pub fn item(&self, number: u32, sample: u32, vocabulary: &Vocabulary) -> Item {
        let (chunk, place) = (sample as usize / CHUNK, sample as usize % CHUNK);
        let chunk = self.chunks[chunk].get_or_init(|| Arc::new(self.encode(chunk, vocabulary)));
        Item {
            entry: chunk.entries[place],
            chunk: chunk.clone(),
            number,
            sample,
        }
    }

    fn encode(&self, chunk: usize, vocabulary: &Vocabulary) -> Chunk {
        let Chunk {
            mut tokens,
            mut entries,
        } = Chunk::default();
        let (mut text, mut ready) = self.starts[chunk];
        for part in self.parts[chunk * CHUNK..].iter().take(CHUNK) {
            let start = tokens.len();
            let prompt = match *part {
                Part::Text(prompt_end, end) => {
                    vocabulary.encode(&self.text[text..prompt_end], &mut tokens);
                    let prompt = tokens.len() - start;
                    vocabulary.encode(&self.text[prompt_end..end], &mut tokens);
                    text = end;
                    prompt
                }
                Part::Tokens(prompt, end) => {
                    tokens.extend_from_slice(&self.ready[ready..end]);
                    ready = end;
                    prompt
                }
            };
            tokens.push(vocabulary.end());
            entries.push(Entry {
                start,
                size: (tokens.len() - start) as u32,
                prompt: prompt as u32,
            });
        }
        Chunk { tokens, entries }
    }

    fn start_part(&mut self) {
        if self.parts.len().is_multiple_of(CHUNK) {
            self.starts.push((self.text.len(), self.ready.len()));
        }
    }
}

impl Sink for Shard {
    fn text(&mut self, _: Key, prompt: Option<&str>, text: &str, _: &[u8]) {
        self.start_part();
        self.text.push_str(prompt.unwrap_or(""));
        let prompt_end = self.text.len();
        self.text.push_str(text);
        self.parts.push(Part::Text(prompt_end, self.text.len()));
    }

    fn tokens(&mut self, _: &str, prompt: usize, tokens: &[u16]) {
        self.start_part();
        self.ready.extend_from_slice(tokens);
        self.parts.push(Part::Tokens(prompt, self.ready.len()));
    }
}

/// A sample in memory, which stands in buffers and rows.
#[derive(Clone)]
pub struct Item {
    pub chunk: Arc<Chunk>,
    pub entry: Entry,
    /// The place of its shard in the manifest.
    pub number: u32,
    pub sample: u32,
}

/// Adds the tokens of the prompt and of the text, and gives how many are the prompt's.
pub fn encode(
    prompt: Option<&str>,
    text: &str,
    vocabulary: &Vocabulary,
    out: &mut Vec<u16>,
) -> usize {
    let start = out.len();
    if let Some(prompt) = prompt {
        vocabulary.encode(prompt, out);
    }
    let count = out.len() - start;
    vocabulary.encode(text, out);
    count
}

/// Reads the samples of a shard's bytes. Ready tokens must be below the size of the vocabulary.
pub fn read(raw: &[u8], kind: Kind, vocabulary: usize, sink: &mut impl Sink) -> Result<(), Damage> {
    match kind {
        Kind::Jsonl => read_lines(raw, sink).ok_or("format"),
        Kind::Tar => read_tar(raw, vocabulary, sink),
    }
}

fn read_lines(raw: &[u8], sink: &mut impl Sink) -> Option<()> {
    if raw.is_empty() {
        return Some(());
    }
    let text = std::str::from_utf8(raw).ok()?;
    let mut found: [Found; 3] = Default::default();
    for (number, line) in text
        .strip_suffix('\n')
        .unwrap_or(text)
        .split('\n')
        .enumerate()
    {
        json::strings_of(line, ["id", "prompt", "text"], &mut found)?;
        let [id, prompt, body] = &found;
        let key = id.string(line)?.map_or(Key::Line(number), Key::Text);
        sink.text(
            key,
            prompt.string(line)?,
            body.string(line)??,
            line.as_bytes(),
        );
    }
    Some(())
}

/// The files of one sample. Other extensions are kept to find one that comes twice.
#[derive(Default)]
struct Group<'a> {
    key: &'a str,
    text: Option<&'a [u8]>,
    fields: Option<&'a [u8]>,
    tokens: Option<&'a [u8]>,
    others: Vec<&'a str>,
}

impl<'a> Group<'a> {
    fn add(&mut self, extension: &'a str, data: &'a [u8]) -> Option<()> {
        let place = match extension {
            "txt" => &mut self.text,
            "json" => &mut self.fields,
            "tok" => &mut self.tokens,
            other => {
                let is_new = !self.others.contains(&other);
                self.others.push(other);
                return is_new.then_some(());
            }
        };
        place.replace(data).is_none().then_some(())
    }

    fn finish(
        &self,
        vocabulary: usize,
        scratch: &mut Vec<u16>,
        sink: &mut impl Sink,
    ) -> Option<()> {
        let fields = match self.fields {
            Some(data) => json::parse_object(data)?,
            None => json::Object::new(),
        };
        match (self.text, self.tokens) {
            (Some(text), None) => {
                let prompt = match fields.get("prompt") {
                    None => None,
                    Some(prompt) => Some(Value::text(prompt)?),
                };
                sink.text(
                    Key::Text(self.key),
                    prompt,
                    std::str::from_utf8(text).ok()?,
                    b"",
                );
            }
            (None, Some(data)) => {
                let prompt = read_tokens(data, vocabulary, scratch)?;
                sink.tokens(self.key, prompt, scratch);
            }
            _ => return None,
        }
        Some(())
    }
}

fn read_tar(raw: &[u8], vocabulary: usize, sink: &mut impl Sink) -> Result<(), Damage> {
    let files = tar::files(raw)?;
    let mut scratch = Vec::new();
    let mut group: Option<Group> = None;
    for file in &files {
        let base = file.name.rfind('/').map_or(0, |slash| slash + 1);
        let Some(dot) = file.name[base..].find('.') else {
            continue;
        };
        let (key, extension) = (&file.name[..base + dot], &file.name[base + dot + 1..]);
        if extension.is_empty() {
            continue;
        }
        if group.as_ref().is_none_or(|group| group.key != key) {
            let last = group.replace(Group {
                key,
                ..Default::default()
            });
            last.map_or(Some(()), |last| last.finish(vocabulary, &mut scratch, sink))
                .ok_or("format")?;
        }
        group
            .as_mut()
            .and_then(|group| group.add(extension, file.data))
            .ok_or("format")?;
    }
    group
        .map_or(Some(()), |last| last.finish(vocabulary, &mut scratch, sink))
        .ok_or("format")
}

/// Reads a token file, and gives how many tokens are the prompt's.
fn read_tokens(data: &[u8], vocabulary: usize, out: &mut Vec<u16>) -> Option<usize> {
    let rest = data.strip_prefix(TOKEN_MAGIC)?;
    let (count, rest) = rest.split_first_chunk::<4>()?;
    let (prompt, rest) = rest.split_first_chunk::<4>()?;
    let (count, prompt) = (
        u32::from_le_bytes(*count) as usize,
        u32::from_le_bytes(*prompt) as usize,
    );
    if prompt > count || count > rest.len() {
        return None;
    }
    out.clear();
    out.reserve(count);
    let mut bytes = rest.iter().map(|&byte| usize::from(byte));
    for _ in 0..count {
        let mut token = bytes.next()?;
        if token >= 0x80 {
            let second = bytes.next()?;
            token = token & 0x7f | (second & 0x7f) << 7;
            if second >= 0x80 {
                let third = bytes.next().filter(|third| *third < 0x80)?;
                token |= third << 14;
            }
        }
        if token >= vocabulary {
            return None;
        }
        out.push(token as u16);
    }
    bytes.next().is_none().then_some(prompt)
}

/// Adds a token file.
pub fn write_tokens(prompt: usize, tokens: &[u16], out: &mut Vec<u8>) {
    out.extend_from_slice(TOKEN_MAGIC);
    out.extend_from_slice(&(tokens.len() as u32).to_le_bytes());
    out.extend_from_slice(&(prompt as u32).to_le_bytes());
    for &token in tokens {
        let mut rest = token;
        while rest >= 0x80 {
            out.push(rest as u8 | 0x80);
            rest >>= 7;
        }
        out.push(rest as u8);
    }
}

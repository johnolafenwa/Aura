//! The samples of a shard, in each of its formats.

use std::path::Path;

use crate::hash::crc_hex;
use crate::json::{self, Value};
use crate::manifest::{Kind, Shard};
use crate::tar;
use crate::vocabulary::Vocabulary;

const TOKEN_MAGIC: &[u8] = b"TOK1";

/// The tokens of a sample, without the end token.
#[derive(Clone)]
pub struct Tokens {
    /// How many of them belong to the prompt.
    pub prompt: usize,
    pub ids: Vec<u16>,
}

/// What a shard holds for a sample. Text becomes tokens when the sample is read.
pub enum Content {
    Text {
        prompt: Option<String>,
        text: String,
    },
    Tokens(Tokens),
}

pub struct Sample {
    pub key: String,
    pub content: Content,
}

impl Sample {
    pub fn tokens(&self, vocabulary: &Vocabulary) -> Tokens {
        match &self.content {
            Content::Text { prompt, text } => encode(prompt.as_deref(), text, vocabulary),
            Content::Tokens(tokens) => tokens.clone(),
        }
    }
}

/// Reads a shard and checks it against its manifest.
pub fn open_shard(
    dir: &Path,
    shard: &Shard,
    kind: Kind,
    vocabulary: &Vocabulary,
) -> Result<Vec<Sample>, &'static str> {
    let data = std::fs::read(dir.join(&shard.file)).map_err(|_| "missing")?;
    if data.len() as u64 != shard.bytes {
        return Err("size");
    }
    if crc_hex(&data) != shard.crc32 {
        return Err("checksum");
    }
    let samples = read(&data, kind, vocabulary.len())?;
    if samples.len() as u64 != shard.samples {
        return Err("samples");
    }
    Ok(samples)
}

/// The samples of a shard's bytes. Ready tokens must be below the size of the vocabulary.
pub fn read(data: &[u8], kind: Kind, vocabulary: usize) -> Result<Vec<Sample>, &'static str> {
    match kind {
        Kind::Jsonl => lines(data)
            .enumerate()
            .map(|(number, line)| read_line(number, line).ok_or("format"))
            .collect(),
        Kind::Tar => read_tar(data, vocabulary),
    }
}

/// The prompt and the text, each encoded alone.
pub fn encode(prompt: Option<&str>, text: &str, vocabulary: &Vocabulary) -> Tokens {
    let mut ids = Vec::new();
    vocabulary.encode(prompt.unwrap_or(""), &mut ids);
    let prompt = ids.len();
    vocabulary.encode(text, &mut ids);
    Tokens { prompt, ids }
}

/// The lines of a `jsonl` shard. The last one may lack its end.
pub fn lines(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    data.strip_suffix(b"\n")
        .unwrap_or(data)
        .split(|&byte| byte == b'\n')
        .filter(|_| !data.is_empty())
}

fn read_line(number: usize, raw: &[u8]) -> Option<Sample> {
    let mut fields = json::parse_object(raw)?;
    let mut string = |field: &str| match fields.remove(field) {
        None => Some(None),
        Some(Value::Text(text)) => Some(Some(text)),
        Some(_) => None,
    };
    let text = string("text")??;
    let prompt = string("prompt")?;
    let key = string("id")?.unwrap_or_else(|| number.to_string());
    Some(Sample {
        key,
        content: Content::Text { prompt, text },
    })
}

/// The files of one sample.
#[derive(Default)]
struct Group<'a> {
    key: &'a str,
    files: Vec<(&'a str, &'a [u8])>,
}

fn read_tar(data: &[u8], vocabulary: usize) -> Result<Vec<Sample>, &'static str> {
    let files = tar::files(data)?;
    let mut groups: Vec<Group> = Vec::new();
    for file in &files {
        let base = file.name.rfind('/').map_or(0, |slash| slash + 1);
        let Some(dot) = file.name[base..].find('.') else {
            continue;
        };
        let (key, extension) = (&file.name[..base + dot], &file.name[base + dot + 1..]);
        if extension.is_empty() {
            continue;
        }
        if groups.last().is_none_or(|group| group.key != key) {
            groups.push(Group {
                key,
                files: Vec::new(),
            });
        }
        groups
            .last_mut()
            .unwrap()
            .files
            .push((extension, file.data));
    }
    groups
        .iter()
        .map(|group| tar_sample(group, vocabulary).ok_or("format"))
        .collect()
}

fn tar_sample(group: &Group, vocabulary: usize) -> Option<Sample> {
    let mut seen = std::collections::HashSet::new();
    if !group
        .files
        .iter()
        .all(|(extension, _)| seen.insert(*extension))
    {
        return None;
    }
    let find = |wanted: &str| {
        group
            .files
            .iter()
            .find(|(extension, _)| *extension == wanted)
            .map(|(_, data)| *data)
    };
    let fields = match find("json") {
        Some(data) => json::parse_object(data)?,
        None => json::Object::new(),
    };
    let content = match (find("txt"), find("tok")) {
        (Some(text), None) => {
            let prompt = match fields.get("prompt") {
                None => None,
                Some(prompt) => Some(prompt.text()?.to_string()),
            };
            Content::Text {
                prompt,
                text: std::str::from_utf8(text).ok()?.to_string(),
            }
        }
        (None, Some(data)) => Content::Tokens(read_tokens(data, vocabulary)?),
        _ => return None,
    };
    Some(Sample {
        key: group.key.to_string(),
        content,
    })
}

fn read_tokens(data: &[u8], vocabulary: usize) -> Option<Tokens> {
    let rest = data.strip_prefix(TOKEN_MAGIC)?;
    let (count, rest) = rest.split_first_chunk::<4>()?;
    let (prompt, mut rest) = rest.split_first_chunk::<4>()?;
    let (count, prompt) = (
        u32::from_le_bytes(*count) as usize,
        u32::from_le_bytes(*prompt) as usize,
    );
    if prompt > count || count > rest.len() {
        return None;
    }
    let mut ids = Vec::with_capacity(count);
    for _ in 0..count {
        let size = rest.iter().take(3).position(|byte| byte & 0x80 == 0)? + 1;
        let (varint, after) = rest.split_at(size);
        let token = varint
            .iter()
            .rev()
            .fold(0, |value, byte| value << 7 | usize::from(byte & 0x7f));
        if token >= vocabulary {
            return None;
        }
        ids.push(token as u16);
        rest = after;
    }
    rest.is_empty().then_some(Tokens { prompt, ids })
}

pub fn write_tokens(tokens: &Tokens) -> Vec<u8> {
    let mut out = TOKEN_MAGIC.to_vec();
    out.extend_from_slice(&(tokens.ids.len() as u32).to_le_bytes());
    out.extend_from_slice(&(tokens.prompt as u32).to_le_bytes());
    for &token in &tokens.ids {
        let mut rest = token;
        while rest >= 0x80 {
            out.push(rest as u8 | 0x80);
            rest >>= 7;
        }
        out.push(rest as u8);
    }
    out
}

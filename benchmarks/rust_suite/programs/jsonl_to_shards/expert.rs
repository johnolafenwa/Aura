//! Turns a file of JSON lines into packed token shards for training a language model.
//!
//! Each line holds one document. Low scores are dropped, the text becomes 16-bit token
//! ids, and the shards have the header that llm.c reads: 256 int32 numbers.
//!
//! Parses the lines in place with simd-json and writes the ids straight into the shard.
use hashbrown::HashMap;
use memchr::memchr2_iter;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};

const SHARD_TOKENS: usize = 200000;
const HEADER: usize = 256 * 4;
const MAGIC: i32 = 20240520;
const END_OF_TEXT: u16 = 0;
const FIRST_BYTE: u16 = 1;
const FIRST_WORD: u16 = 257;
const SYLLABLES: [&str; 16] = [
    "ba", "chi", "do", "fen", "gra", "hu", "ist", "jo", "ka", "lem", "mo", "né", "or", "pi", "qua",
    "ru",
];
const SOURCES: [&str; 4] = ["web", "books", "code", "forum"];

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
struct Document<'a> {
    id: i64,
    score: f64,
    source: &'a str,
    #[serde(borrow)]
    text: Cow<'a, str>,
}

fn make_word(rng: &mut Rng, word: &mut String) {
    for _ in 0..1 + rng.next() % 4 {
        *word += SYLLABLES[(rng.next() % 16) as usize];
    }
}

fn make_text(words: &[String], rng: &mut Rng, text: &mut String) {
    let mut digits = itoa::Buffer::new();
    text.clear();
    for i in 0..20 + rng.next() % 200 {
        if i > 0 {
            text.push(if rng.next() % 25 == 0 { '\n' } else { ' ' });
        }
        match rng.next() % 30 {
            0 => make_word(rng, text),
            1 => {
                text.push('"');
                *text += digits.format(rng.next() % 10000);
                text.push('"');
            }
            _ => {
                let id = rng.next();
                *text += &words[(id % (1 + rng.next() % words.len() as i64)) as usize];
            }
        }
    }
}

fn write_documents(path: &str, count: i64, words: &[String], rng: &mut Rng) -> io::Result<()> {
    let mut file = BufWriter::with_capacity(1 << 20, File::create(path)?);
    let mut text = String::new();
    for id in 0..count {
        let score = (rng.next() % 1000) as f64 / 1000.0;
        let source = SOURCES[(rng.next() % 4) as usize];
        make_text(words, rng, &mut text);
        let document = Document {
            id,
            score,
            source,
            text: Cow::Borrowed(&text),
        };
        serde_json::to_writer(&mut file, &document)?;
        file.write_all(b"\n")?;
    }
    file.flush()
}

struct ShardWriter<'a> {
    directory: &'a str,
    data: Vec<u8>,
    tokens: usize,
    shards: usize,
}

impl ShardWriter<'_> {
    #[inline]
    fn push(&mut self, token: u16) -> io::Result<()> {
        self.data.extend_from_slice(&token.to_le_bytes());
        if self.data.len() == HEADER + SHARD_TOKENS * 2 {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        let count = (self.data.len() - HEADER) / 2;
        if count == 0 {
            return Ok(());
        }
        for (place, number) in [MAGIC, 1, count as i32].iter().enumerate() {
            self.data[place * 4..place * 4 + 4].copy_from_slice(&number.to_le_bytes());
        }
        fs::write(shard_path(self.directory, self.shards), &self.data)?;
        self.shards += 1;
        self.tokens += count;
        self.data.truncate(HEADER);
        Ok(())
    }
}

fn shard_path(directory: &str, number: usize) -> String {
    format!("{directory}/train_{number:06}.bin")
}

fn encode(ids: &HashMap<&[u8], u16>, text: &[u8], out: &mut ShardWriter) -> io::Result<()> {
    let mut start = 0;
    let mut after_space = false;
    for end in memchr2_iter(b' ', b'\n', text).chain([text.len()]) {
        let word = &text[start..end];
        if let Some(&id) = ids.get(word) {
            out.push(id)?;
        } else {
            if after_space {
                out.push(FIRST_BYTE + 32)?;
            }
            for &byte in word {
                out.push(FIRST_BYTE + byte as u16)?;
            }
        }
        after_space = text.get(end) == Some(&b' ');
        if text.get(end) == Some(&b'\n') {
            out.push(FIRST_BYTE + 10)?;
        }
        start = end + 1;
    }
    Ok(())
}

fn checksum(directory: &str, shards: usize) -> io::Result<u64> {
    let mut sum = 0;
    for number in 0..shards {
        let data = fs::read(shard_path(directory, number))?;
        let count = i32::from_le_bytes([data[8], data[9], data[10], data[11]]) as usize;
        assert_eq!(data.len(), HEADER + count * 2);
        for &pair in data[HEADER..].as_chunks::<2>().0 {
            sum = (sum * 31 + u16::from_le_bytes(pair) as u64) % 1000000007;
        }
    }
    Ok(sum)
}

fn main() -> io::Result<()> {
    let directory = std::env::args().nth(1).unwrap();
    let count = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 301 };
    let mut words = vec![String::new(); 5000];
    for word in &mut words {
        make_word(&mut rng, word);
    }
    let mut ids: HashMap<&[u8], u16> = HashMap::new();
    for word in &words {
        let id = FIRST_WORD + ids.len() as u16;
        ids.entry(word.as_bytes()).or_insert(id);
    }
    let path = format!("{directory}/documents.jsonl");
    write_documents(&path, count, &words, &mut rng)?;

    let mut writer = ShardWriter {
        directory: &directory,
        data: Vec::with_capacity(HEADER + SHARD_TOKENS * 2),
        tokens: 0,
        shards: 0,
    };
    writer.data.resize(HEADER, 0);
    let mut kept = 0;
    let mut documents = 0;
    let mut data = fs::read(&path)?;
    let mut buffers = simd_json::Buffers::default();
    for line in data.split_mut(|&byte| byte == b'\n') {
        if line.is_empty() {
            continue;
        }
        documents += 1;
        let document: Document = simd_json::serde::from_slice_with_buffers(line, &mut buffers)
            .map_err(io::Error::other)?;
        if document.score < 0.2 || document.source == "forum" && document.score < 0.5 {
            continue;
        }
        kept += 1;
        writer.push(END_OF_TEXT)?;
        encode(&ids, document.text.as_bytes(), &mut writer)?;
    }
    writer.flush()?;
    let sum = checksum(&directory, writer.shards)?;
    println!(
        "jsonl_to_shards documents={documents} kept={kept} tokens={} shards={} checksum={sum}",
        writer.tokens, writer.shards
    );
    Ok(())
}

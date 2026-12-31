//! Turns a file of JSON lines into packed token shards for training a language model.
//!
//! Each line holds one document. Low scores are dropped, the text becomes 16-bit token
//! ids, and the shards have the header that llm.c reads: 256 int32 numbers.
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, BufWriter, Write};

const SHARD_TOKENS: usize = 200000;
const HEADER_NUMBERS: usize = 256;
const MAGIC: i64 = 20240520;
const END_OF_TEXT: i64 = 0;
const FIRST_BYTE: i64 = 1;
const FIRST_WORD: i64 = 257;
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
struct Document {
    id: i64,
    score: f64,
    source: String,
    text: String,
}

fn make_word(rng: &mut Rng) -> String {
    let mut word = String::new();
    for _ in 0..1 + rng.next() % 4 {
        word += SYLLABLES[(rng.next() % 16) as usize];
    }
    word
}

fn make_text(words: &[String], rng: &mut Rng) -> String {
    let mut text = String::new();
    for i in 0..20 + rng.next() % 200 {
        if i > 0 {
            text.push(if rng.next() % 25 == 0 { '\n' } else { ' ' });
        }
        match rng.next() % 30 {
            0 => text += &make_word(rng),
            1 => text += &format!("\"{}\"", rng.next() % 10000),
            // Common words have low numbers.
            _ => {
                let id = rng.next();
                text += &words[(id % (1 + rng.next() % words.len() as i64)) as usize];
            }
        }
    }
    text
}

fn write_documents(path: &str, count: i64, words: &[String], rng: &mut Rng) -> io::Result<()> {
    let mut file = BufWriter::new(File::create(path)?);
    for id in 0..count {
        let document = Document {
            id,
            score: (rng.next() % 1000) as f64 / 1000.0,
            source: SOURCES[(rng.next() % 4) as usize].to_string(),
            text: make_text(words, rng),
        };
        serde_json::to_writer(&mut file, &document)?;
        file.write_all(b"\n")?;
    }
    file.flush()
}

struct Tokenizer {
    ids: HashMap<String, i64>,
}

impl Tokenizer {
    /// A known word with the space before it is one token. Other text becomes bytes.
    fn encode(&self, text: &str, out: &mut Vec<i64>) {
        for (number, line) in text.split('\n').enumerate() {
            if number > 0 {
                out.push(FIRST_BYTE + 10);
            }
            for (place, word) in line.split(' ').enumerate() {
                if let Some(&id) = self.ids.get(word) {
                    out.push(id);
                } else {
                    if place > 0 {
                        out.push(FIRST_BYTE + 32);
                    }
                    out.extend(word.bytes().map(|byte| FIRST_BYTE + byte as i64));
                }
            }
        }
    }
}

struct ShardWriter {
    directory: String,
    tokens: Vec<i64>,
    shards: usize,
}

impl ShardWriter {
    fn add(&mut self, ids: &[i64]) -> io::Result<()> {
        for &id in ids {
            self.tokens.push(id);
            if self.tokens.len() == SHARD_TOKENS {
                self.flush()?;
            }
        }
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.tokens.is_empty() {
            return Ok(());
        }
        let mut data = Vec::with_capacity(HEADER_NUMBERS * 4 + self.tokens.len() * 2);
        for number in [MAGIC, 1, self.tokens.len() as i64] {
            data.extend((number as i32).to_le_bytes());
        }
        data.resize(HEADER_NUMBERS * 4, 0);
        for &token in &self.tokens {
            data.extend((token as u16).to_le_bytes());
        }
        fs::write(shard_path(&self.directory, self.shards), data)?;
        self.shards += 1;
        self.tokens.clear();
        Ok(())
    }
}

fn shard_path(directory: &str, number: usize) -> String {
    format!("{directory}/train_{number:06}.bin")
}

#[derive(Default)]
struct Totals {
    documents: usize,
    kept: usize,
    tokens: usize,
}

fn convert(path: &str, tokenizer: &Tokenizer, writer: &mut ShardWriter) -> io::Result<Totals> {
    let mut totals = Totals::default();
    for line in BufReader::new(File::open(path)?).lines() {
        totals.documents += 1;
        let document: Document = serde_json::from_str(&line?)?;
        if document.score < 0.2 || document.source == "forum" && document.score < 0.5 {
            continue;
        }
        let mut ids = vec![END_OF_TEXT];
        tokenizer.encode(&document.text, &mut ids);
        totals.kept += 1;
        totals.tokens += ids.len();
        writer.add(&ids)?;
    }
    writer.flush()?;
    Ok(totals)
}

/// Reads the shards back and checks each header.
fn checksum(directory: &str, shards: usize) -> io::Result<i64> {
    let mut sum = 0;
    for number in 0..shards {
        let data = fs::read(shard_path(directory, number))?;
        let count = i32::from_le_bytes([data[8], data[9], data[10], data[11]]) as usize;
        assert_eq!(data.len(), HEADER_NUMBERS * 4 + count * 2);
        for &pair in data[HEADER_NUMBERS * 4..].as_chunks::<2>().0 {
            let token = u16::from_le_bytes(pair) as i64;
            sum = (sum * 31 + token) % 1000000007;
        }
    }
    Ok(sum)
}

fn main() -> io::Result<()> {
    let directory = std::env::args().nth(1).unwrap();
    let count = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 301 };
    let words: Vec<String> = (0..5000).map(|_| make_word(&mut rng)).collect();
    let mut tokenizer = Tokenizer {
        ids: HashMap::new(),
    };
    for word in &words {
        let id = FIRST_WORD + tokenizer.ids.len() as i64;
        tokenizer.ids.entry(word.clone()).or_insert(id);
    }
    let path = format!("{directory}/documents.jsonl");
    write_documents(&path, count, &words, &mut rng)?;
    let mut writer = ShardWriter {
        directory: directory.clone(),
        tokens: Vec::new(),
        shards: 0,
    };
    let totals = convert(&path, &tokenizer, &mut writer)?;
    let sum = checksum(&directory, writer.shards)?;
    println!(
        "jsonl_to_shards documents={} kept={} tokens={} shards={} checksum={sum}",
        totals.documents, totals.kept, totals.tokens, writer.shards
    );
    Ok(())
}

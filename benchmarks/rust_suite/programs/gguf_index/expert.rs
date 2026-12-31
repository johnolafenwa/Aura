//! Indexes a folder of GGUF model files, the format of llama.cpp, without loading weights.
//!
//! Maps each file and leaves all names where they are, and turns whole arrays of numbers at
//! a time. The files are written first, which is not timed as work.
use hashbrown::HashMap;
use memmap2::Mmap;
use std::fs::{self, File};
use std::io;
use std::time::Instant;

const ALIGNMENT: usize = 32;
const UINT32: u32 = 4;
const INT32: u32 = 5;
const FLOAT32: u32 = 6;
const BOOL: u32 = 7;
const STRING: u32 = 8;
const ARRAY: u32 = 9;
const UINT64: u32 = 10;
const FLOAT16_TENSOR: u32 = 1;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// Builds one file in memory.
struct Writer {
    data: Vec<u8>,
}

impl Writer {
    fn u32(&mut self, value: u32) {
        self.data.extend(value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.data.extend(value.to_le_bytes());
    }

    fn text(&mut self, value: &str) {
        self.u64(value.len() as u64);
        self.data.extend(value.as_bytes());
    }

    fn key(&mut self, name: &str, kind: u32) {
        self.text(name);
        self.u32(kind);
    }

    fn array(&mut self, name: &str, kind: u32, count: usize) {
        self.key(name, ARRAY);
        self.u32(kind);
        self.u64(count as u64);
    }
}

fn make_word(rng: &mut Rng) -> String {
    let mut word = String::new();
    if rng.next() % 3 == 0 {
        word.push('▁');
    }
    for _ in 0..1 + rng.next() % 9 {
        word.push((b'a' + (rng.next() % 26) as u8) as char);
    }
    word
}

fn write_file(path: &str, vocabulary: usize, blocks: usize, rng: &mut Rng) -> io::Result<()> {
    let mut out = Writer {
        data: b"GGUF".to_vec(),
    };
    let names = [
        "attn_q",
        "attn_k",
        "attn_v",
        "attn_output",
        "ffn_up",
        "ffn_down",
        "attn_norm",
        "ffn_norm",
    ];
    out.u32(3);
    out.u64((blocks * names.len()) as u64);
    out.u64(11);
    out.key("general.architecture", STRING);
    out.text("llama");
    out.key("general.name", STRING);
    out.text(&make_word(rng));
    out.key("general.alignment", UINT32);
    out.u32(ALIGNMENT as u32);
    out.key("general.parameter_count", UINT64);
    out.u64(rng.next() as u64 * 8);
    out.key("llama.block_count", UINT32);
    out.u32(blocks as u32);
    out.key("tokenizer.ggml.model", STRING);
    out.text("llama");
    out.array("tokenizer.ggml.tokens", STRING, vocabulary);
    for _ in 0..vocabulary {
        out.text(&make_word(rng));
    }
    out.array("tokenizer.ggml.scores", FLOAT32, vocabulary);
    for _ in 0..vocabulary {
        // The bits of a number between -32 and -0.25.
        let exponent = 125 + rng.next() as u32 % 7;
        out.u32(1 << 31 | exponent << 23 | (rng.next() as u32 & 8388607));
    }
    out.array("tokenizer.ggml.token_type", INT32, vocabulary);
    for _ in 0..vocabulary {
        out.u32(1 + rng.next() as u32 % 6);
    }
    out.array("tokenizer.ggml.merges", STRING, vocabulary);
    for _ in 0..vocabulary {
        let left = make_word(rng);
        out.text(&(left + " " + &make_word(rng)));
    }
    out.key("tokenizer.ggml.add_bos_token", BOOL);
    out.data.push(1);
    let mut offset = 0;
    for block in 0..blocks {
        for name in names {
            let rows = if name.ends_with("norm") {
                1
            } else {
                1 + rng.next() as usize % 4
            };
            let kind = if rows == 1 { 0 } else { FLOAT16_TENSOR };
            out.text(&format!("blk.{block}.{name}.weight"));
            out.u32(2);
            out.u64(16);
            out.u64(rows as u64);
            out.u32(kind);
            out.u64(offset as u64);
            offset += (16 * rows * if kind == 0 { 4 } else { 2 }).next_multiple_of(ALIGNMENT);
        }
    }
    let size = out.data.len().next_multiple_of(ALIGNMENT) + offset;
    out.data.resize(size, 0);
    fs::write(path, out.data)
}

enum Value<'a> {
    Number(i64),
    Flag,
    Text(&'a str),
    Texts(Vec<&'a str>),
    Reals(Vec<f32>),
    Numbers(Vec<i32>),
}

struct TensorInfo<'a> {
    name: &'a str,
    count: usize,
    kind: u32,
    offset: usize,
}

struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    #[inline]
    fn take(&mut self, size: usize) -> io::Result<&'a [u8]> {
        let (part, rest) = self
            .rest
            .split_at_checked(size)
            .ok_or(io::ErrorKind::UnexpectedEof)?;
        self.rest = rest;
        Ok(part)
    }

    #[inline]
    fn chunk<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let (part, rest) = self
            .rest
            .split_first_chunk()
            .ok_or(io::ErrorKind::UnexpectedEof)?;
        self.rest = rest;
        Ok(*part)
    }

    fn u32(&mut self) -> io::Result<u32> {
        self.chunk().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> io::Result<u64> {
        self.chunk().map(u64::from_le_bytes)
    }

    fn text(&mut self) -> io::Result<&'a str> {
        let size = self.u64()? as usize;
        std::str::from_utf8(self.take(size)?).map_err(io::Error::other)
    }

    fn array(&mut self) -> io::Result<Value<'a>> {
        let kind = self.u32()?;
        let count = self.u64()? as usize;
        if kind == STRING {
            let mut texts = Vec::with_capacity(count.min(self.rest.len() / 8));
            for _ in 0..count {
                texts.push(self.text()?);
            }
            return Ok(Value::Texts(texts));
        }
        let words = self.take(count.saturating_mul(4))?.as_chunks().0.iter();
        match kind {
            FLOAT32 => Ok(Value::Reals(
                words.map(|&word| f32::from_le_bytes(word)).collect(),
            )),
            INT32 => Ok(Value::Numbers(
                words.map(|&word| i32::from_le_bytes(word)).collect(),
            )),
            _ => Err(io::Error::other(format!("no arrays of type {kind}"))),
        }
    }

    fn value(&mut self, kind: u32) -> io::Result<Value<'a>> {
        Ok(match kind {
            UINT32 => Value::Number(self.u32()? as i64),
            INT32 => Value::Number(self.u32()? as i32 as i64),
            UINT64 => Value::Number(self.u64()? as i64),
            BOOL => {
                self.take(1)?;
                Value::Flag
            }
            STRING => Value::Text(self.text()?),
            ARRAY => self.array()?,
            _ => return Err(io::Error::other(format!("unknown type {kind}"))),
        })
    }

    fn tensor(&mut self) -> io::Result<TensorInfo<'a>> {
        let name = self.text()?;
        let mut count = 1;
        for _ in 0..self.u32()? {
            count *= self.u64()? as usize;
        }
        Ok(TensorInfo {
            name,
            count,
            kind: self.u32()?,
            offset: self.u64()? as usize,
        })
    }
}

struct Model<'a> {
    metadata: Vec<(&'a str, Value<'a>)>,
    tensors: Vec<TensorInfo<'a>>,
    data_size: usize,
}

fn read_model(data: &[u8]) -> io::Result<Model<'_>> {
    let mut reader = Reader { rest: data };
    if reader.take(4)? != b"GGUF" || reader.u32()? != 3 {
        return Err(io::Error::other("this is not a GGUF file"));
    }
    let tensor_count = reader.u64()?;
    let key_count = reader.u64()?;
    let mut metadata = Vec::new();
    for _ in 0..key_count {
        let key = reader.text()?;
        let kind = reader.u32()?;
        metadata.push((key, reader.value(kind)?));
    }
    let tensors = (0..tensor_count).map(|_| reader.tensor());
    let tensors = tensors.collect::<io::Result<_>>()?;
    let start = (data.len() - reader.rest.len()).next_multiple_of(ALIGNMENT);
    Ok(Model {
        metadata,
        tensors,
        data_size: data.len().saturating_sub(start),
    })
}

#[derive(Default)]
struct Totals {
    files: usize,
    keys: usize,
    tokens: usize,
    distinct: usize,
    merges: usize,
    score: f64,
    parameters: usize,
    checksum: i64,
}

impl Totals {
    fn mix(&mut self, value: i64) {
        self.checksum = (self.checksum * 31 + value) % 1000000007;
    }

    fn add(&mut self, model: &Model) -> io::Result<()> {
        self.files += 1;
        self.keys += model.metadata.len();
        for (key, value) in &model.metadata {
            match value {
                Value::Texts(texts) => {
                    if key.ends_with("tokens") {
                        let mut ids = HashMap::with_capacity(texts.len());
                        for text in texts {
                            ids.insert(*text, ids.len() as u32);
                        }
                        self.tokens += texts.len();
                        self.distinct += ids.len();
                    } else {
                        self.merges += texts.len();
                    }
                    for text in texts {
                        self.mix(text.len() as i64);
                    }
                }
                Value::Reals(numbers) => {
                    self.score += numbers.iter().map(|&number| number as f64).sum::<f64>();
                }
                Value::Numbers(numbers) => {
                    for &number in numbers {
                        self.mix(number as i64);
                    }
                }
                Value::Text(text) => self.mix(text.len() as i64),
                Value::Number(number) => self.mix(*number),
                Value::Flag => self.mix(1),
            }
        }
        for tensor in &model.tensors {
            let count = tensor.count;
            let width = if tensor.kind == FLOAT16_TENSOR { 2 } else { 4 };
            let end = tensor.offset + count * width;
            if tensor.offset % ALIGNMENT != 0 || end > model.data_size {
                return Err(io::Error::other(format!(
                    "{} is not in the file",
                    tensor.name
                )));
            }
            self.parameters += count;
            self.mix((tensor.offset + tensor.name.len()) as i64);
        }
        Ok(())
    }
}

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let directory = &args[1];
    let numbers: Vec<usize> = args[2..].iter().map(|arg| arg.parse().unwrap()).collect();
    let mut rng = Rng { state: 315 };
    for number in 0..numbers[0] {
        let path = format!("{directory}/model-{number:03}.gguf");
        write_file(&path, numbers[1], numbers[2], &mut rng)?;
    }
    let mut totals = Totals::default();
    let started = Instant::now();
    let mut names = Vec::new();
    for entry in fs::read_dir(directory)? {
        names.push(entry?.file_name().to_string_lossy().into_owned());
    }
    names.sort();
    for name in names.iter().filter(|name| name.ends_with(".gguf")) {
        // SAFETY: nothing else changes the file while it is mapped.
        let data = unsafe { Mmap::map(&File::open(format!("{directory}/{name}"))?)? };
        totals.add(&read_model(&data)?)?;
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    println!(
        "gguf_index files={} keys={} tokens={} distinct={} merges={} score={:.2} parameters={} checksum={}",
        totals.files,
        totals.keys,
        totals.tokens,
        totals.distinct,
        totals.merges,
        totals.score,
        totals.parameters,
        totals.checksum
    );
    Ok(())
}

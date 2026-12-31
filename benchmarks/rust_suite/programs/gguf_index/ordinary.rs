//! Indexes a folder of GGUF model files, the format of llama.cpp, without loading weights.
//!
//! Reads the metadata of each file with its vocabulary, scores and merges, then the table
//! of tensors, and checks that the tensors fit in the file. The files are written first,
//! which is not timed as work.
use std::collections::HashMap;
use std::fs;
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

enum Value {
    Number(i64),
    Real(f64),
    Flag,
    Text(String),
    Items(Vec<Value>),
}

struct TensorInfo {
    name: String,
    shape: Vec<usize>,
    kind: u32,
    offset: usize,
}

struct Reader {
    data: Vec<u8>,
    at: usize,
}

impl Reader {
    fn take(&mut self, size: usize) -> io::Result<&[u8]> {
        let part = self
            .at
            .checked_add(size)
            .and_then(|end| self.data.get(self.at..end))
            .ok_or(io::ErrorKind::UnexpectedEof)?;
        self.at += size;
        Ok(part)
    }

    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn u64(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    fn text(&mut self) -> io::Result<String> {
        let size = self.u64()? as usize;
        String::from_utf8(self.take(size)?.to_vec()).map_err(io::Error::other)
    }

    fn value(&mut self, kind: u32) -> io::Result<Value> {
        Ok(match kind {
            UINT32 => Value::Number(self.u32()? as i64),
            INT32 => Value::Number(self.u32()? as i32 as i64),
            UINT64 => Value::Number(self.u64()? as i64),
            FLOAT32 => Value::Real(f32::from_bits(self.u32()?) as f64),
            BOOL => {
                self.take(1)?;
                Value::Flag
            }
            STRING => Value::Text(self.text()?),
            ARRAY => {
                let item_kind = self.u32()?;
                let count = self.u64()?;
                let items = (0..count).map(|_| self.value(item_kind));
                Value::Items(items.collect::<io::Result<_>>()?)
            }
            _ => return Err(io::Error::other(format!("unknown type {kind}"))),
        })
    }

    fn tensor(&mut self) -> io::Result<TensorInfo> {
        let name = self.text()?;
        let dimensions = self.u32()?;
        let shape = (0..dimensions).map(|_| Ok(self.u64()? as usize));
        Ok(TensorInfo {
            name,
            shape: shape.collect::<io::Result<_>>()?,
            kind: self.u32()?,
            offset: self.u64()? as usize,
        })
    }
}

struct Model {
    /// In the order of the file.
    metadata: Vec<(String, Value)>,
    tensors: Vec<TensorInfo>,
    data_size: usize,
}

fn read_model(path: &str) -> io::Result<Model> {
    let mut reader = Reader {
        data: fs::read(path)?,
        at: 0,
    };
    if reader.take(4)? != b"GGUF" || reader.u32()? != 3 {
        return Err(io::Error::other(format!("{path} is not a GGUF file")));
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
    let start = reader.at.next_multiple_of(ALIGNMENT);
    Ok(Model {
        metadata,
        tensors,
        data_size: reader.data.len().saturating_sub(start),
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
        let mut ids: HashMap<String, usize> = HashMap::new();
        for (key, value) in &model.metadata {
            match value {
                Value::Items(items) => {
                    let is_tokens = key.ends_with("tokens");
                    if is_tokens {
                        self.tokens += items.len();
                    }
                    if key.ends_with("merges") {
                        self.merges += items.len();
                    }
                    for item in items {
                        match item {
                            Value::Text(text) => {
                                if is_tokens {
                                    ids.insert(text.clone(), ids.len());
                                }
                                self.mix(text.len() as i64);
                            }
                            Value::Real(number) => self.score += number,
                            Value::Number(number) => self.mix(*number),
                            _ => {}
                        }
                    }
                }
                Value::Text(text) => self.mix(text.len() as i64),
                Value::Number(number) => self.mix(*number),
                _ => self.mix(1),
            }
        }
        self.distinct += ids.len();
        for tensor in &model.tensors {
            let count: usize = tensor.shape.iter().product();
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
        totals.add(&read_model(&format!("{directory}/{name}"))?)?;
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

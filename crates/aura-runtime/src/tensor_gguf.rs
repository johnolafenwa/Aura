//! Reading GGUF files, the format llama.cpp keeps a model in: a header of
//! named values, a list of tensors, and the tensors' elements.
//!
//! All numbers are little-endian. A name or text is a 64-bit length and
//! its UTF-8 bytes. A tensor's axes are listed fastest first, so they are
//! turned over here: a matrix has the shape a safetensors file gives it.

use super::tensor_quant::{Format, Layout};
use super::*;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::sync::Mutex;

const MAGIC: [u8; 4] = *b"GGUF";
/// The most axes a tensor of the format has.
const MAX_RANK: u32 = 4;
/// Lists inside lists deeper than this are refused.
const MAX_NESTING: usize = 4;

/// A named value of the header.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Entry {
    Ints(Vec<i64>),
    Floats(Vec<f64>),
    Texts(Vec<String>),
    /// A value no reader here gives, and why.
    Other(&'static str),
}

/// One tensor of the file.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Tensor {
    name: String,
    /// The axes, slowest first.
    shape: Vec<usize>,
    kind: u32,
    /// Where its elements start in the file, and their bytes.
    start: u64,
    bytes: usize,
}

pub(super) struct Gguf {
    entries: HashMap<String, Entry>,
    tensors: Vec<Tensor>,
}

/// How a tensor's elements are kept, by the format's number: a dtype by
/// its safetensors name, or a packed format.
enum Kind {
    Plain(&'static str, usize),
    Packed(Format),
}

fn kind_of(kind: u32) -> Option<Kind> {
    if let Some(format) = Format::from_code(kind.into()) {
        return Some(Kind::Packed(format));
    }
    Some(match kind {
        0 => Kind::Plain("F32", 4),
        1 => Kind::Plain("F16", 2),
        24 => Kind::Plain("I8", 1),
        25 => Kind::Plain("I16", 2),
        26 => Kind::Plain("I32", 4),
        27 => Kind::Plain("I64", 8),
        28 => Kind::Plain("F64", 8),
        30 => Kind::Plain("BF16", 2),
        _ => return None,
    })
}

/// Reads the header, and never past the end of the file: a length is
/// checked against the bytes that are left before anything is reserved.
struct Header<R> {
    from: R,
    at: u64,
    size: u64,
}

type Outcome<T> = std::result::Result<T, String>;

impl<R: Read> Header<R> {
    fn bytes(&mut self, count: u64) -> Outcome<Vec<u8>> {
        if count > self.size - self.at {
            return Err("ends inside its header".to_string());
        }
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(count as usize)
            .map_err(|_| "has a header too large for memory".to_string())?;
        bytes.resize(count as usize, 0);
        self.from
            .read_exact(&mut bytes)
            .map_err(|error| format!("cannot be read: {error}"))?;
        self.at += count;
        Ok(bytes)
    }

    fn number<const N: usize>(&mut self) -> Outcome<[u8; N]> {
        if N as u64 > self.size - self.at {
            return Err("ends inside its header".to_string());
        }
        let mut bytes = [0; N];
        self.from
            .read_exact(&mut bytes)
            .map_err(|error| format!("cannot be read: {error}"))?;
        self.at += N as u64;
        Ok(bytes)
    }

    fn u32(&mut self) -> Outcome<u32> {
        self.number().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Outcome<u64> {
        self.number().map(u64::from_le_bytes)
    }

    /// A count of things that take at least `each` bytes in the file.
    fn count(&mut self, each: u64) -> Outcome<usize> {
        let count = self.u64()?;
        if count > (self.size - self.at) / each {
            return Err("ends inside its header".to_string());
        }
        Ok(count as usize)
    }

    fn text(&mut self) -> Outcome<std::result::Result<String, ()>> {
        let length = self.u64()?;
        Ok(String::from_utf8(self.bytes(length)?).map_err(|_| ()))
    }

    fn name(&mut self) -> Outcome<String> {
        self.text()?
            .map_err(|()| "has a name that is not UTF-8".to_string())
    }

    /// `count` values of the type numbered `kind`.
    fn values(&mut self, kind: u32, count: usize, depth: usize) -> Outcome<Entry> {
        const TOO_LARGE: Entry = Entry::Other("holds an integer past the largest `int64`");
        macro_rules! numbers {
            ($ty:ty, $entry:ident, $width:literal) => {{
                let bytes = self.bytes((count as u64).saturating_mul($width))?;
                Entry::$entry(
                    bytes
                        .chunks_exact($width)
                        .map(|chunk| <$ty>::from_le_bytes(chunk.try_into().expect("a chunk")))
                        .map(Into::into)
                        .collect(),
                )
            }};
        }
        Ok(match kind {
            // A flag is a byte, one or zero.
            0 | 7 => numbers!(u8, Ints, 1),
            1 => numbers!(i8, Ints, 1),
            2 => numbers!(u16, Ints, 2),
            3 => numbers!(i16, Ints, 2),
            4 => numbers!(u32, Ints, 4),
            5 => numbers!(i32, Ints, 4),
            6 => numbers!(f32, Floats, 4),
            8 => {
                let mut texts = Vec::new();
                let mut readable = true;
                for _ in 0..count {
                    match self.text()? {
                        Ok(text) => texts.push(text),
                        Err(()) => readable = false,
                    }
                }
                if readable {
                    Entry::Texts(texts)
                } else {
                    Entry::Other("holds text that is not UTF-8")
                }
            }
            9 => {
                if depth == MAX_NESTING {
                    return Err("nests lists too deeply".to_string());
                }
                let mut only = None;
                for _ in 0..count {
                    let inner = self.u32()?;
                    let length = self.count(least_bytes(inner))?;
                    only = Some(self.values(inner, length, depth + 1)?);
                }
                match only {
                    // The value itself is a list, which counts once.
                    Some(list) if depth == 0 => list,
                    _ => Entry::Other("holds lists of lists"),
                }
            }
            10 => {
                let bytes = self.bytes((count as u64).saturating_mul(8))?;
                bytes
                    .chunks_exact(8)
                    .map(|chunk| u64::from_le_bytes(chunk.try_into().expect("a chunk")))
                    .map(|value| i64::try_from(value).ok())
                    .collect::<Option<_>>()
                    .map_or(TOO_LARGE, Entry::Ints)
            }
            11 => numbers!(i64, Ints, 8),
            12 => numbers!(f64, Floats, 8),
            other => return Err(format!("has a value of unknown type {other}")),
        })
    }
}

/// The least bytes a value of the type numbered `kind` takes.
fn least_bytes(kind: u32) -> u64 {
    match kind {
        2 | 3 => 2,
        4..=6 => 4,
        8 | 10..=12 => 8,
        9 => 12,
        _ => 1,
    }
}

impl Gguf {
    /// The header of a file of `size` bytes. An error says what is wrong
    /// with the file.
    fn read(from: impl Read, size: u64) -> Outcome<Self> {
        let mut header = Header { from, at: 0, size };
        if header.number::<4>()? != MAGIC {
            return Err("is not a GGUF file".to_string());
        }
        let version = header.u32()?;
        if !(2..=3).contains(&version) {
            return Err(format!(
                "has GGUF version {version}; versions 2 and 3 are read"
            ));
        }
        // A tensor takes a name, a rank, a type and an offset at least,
        // and an entry a name, a type and a byte.
        let tensor_count = header.count(24)?;
        let entry_count = header.count(13)?;
        let mut entries = HashMap::new();
        for _ in 0..entry_count {
            let name = header.name()?;
            let kind = header.u32()?;
            let value = header.values(kind, 1, 0)?;
            if entries.insert(name.clone(), value).is_some() {
                return Err(format!("has two values named `{name}`"));
            }
        }
        let mut tensors = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for _ in 0..tensor_count {
            let name = header.name()?;
            let wrongly = || format!("describes tensor `{name}` wrongly");
            let rank = header.u32()?;
            if rank > MAX_RANK {
                return Err(wrongly());
            }
            let mut shape = Vec::new();
            for _ in 0..rank {
                shape.push(usize::try_from(header.u64()?).map_err(|_| wrongly())?);
            }
            shape.reverse();
            if shape.is_empty() {
                shape.push(1);
            }
            let kind = header.u32()?;
            let start = header.u64()?;
            let count = shape
                .iter()
                .try_fold(1_usize, |count, &axis| count.checked_mul(axis))
                .ok_or_else(wrongly)?;
            // A tensor of a type not read here has no known size. It is
            // listed, and refused when it is asked for.
            let bytes = match kind_of(kind) {
                Some(Kind::Plain(_, width)) => count.checked_mul(width).ok_or_else(wrongly)?,
                Some(Kind::Packed(format)) => {
                    let (block, bytes) = format.file_block();
                    if !shape[shape.len() - 1].is_multiple_of(block) {
                        return Err(wrongly());
                    }
                    (count / block).checked_mul(bytes).ok_or_else(wrongly)?
                }
                None => 0,
            };
            if !seen.insert(name.clone()) {
                return Err(format!("has two tensors named `{name}`"));
            }
            tensors.push(Tensor {
                name,
                shape,
                kind,
                start,
                bytes,
            });
        }
        let alignment = match entries.get("general.alignment") {
            None => 32,
            Some(Entry::Ints(values)) => match values[..] {
                [value] if value > 0 && (value as u64).is_power_of_two() => value as u64,
                _ => return Err("has an alignment that is not a power of two".to_string()),
            },
            Some(_) => return Err("has an alignment that is not a power of two".to_string()),
        };
        let data = header
            .at
            .checked_next_multiple_of(alignment)
            .ok_or_else(|| "ends inside its header".to_string())?;
        for tensor in &mut tensors {
            let start = data.checked_add(tensor.start);
            let end = start.and_then(|start| start.checked_add(tensor.bytes as u64));
            match (start, end) {
                (Some(start), Some(end)) if end <= size => tensor.start = start,
                _ => return Err(format!("describes tensor `{}` wrongly", tensor.name)),
            }
        }
        Ok(Self { entries, tensors })
    }

    /// The tensor `name` of this header, which is that of `path`.
    fn tensor(&self, path: &str, name: &str) -> Outcome<&Tensor> {
        self.tensors
            .iter()
            .find(|tensor| tensor.name == name)
            .ok_or_else(|| format!("`{path}` has no tensor `{name}`"))
    }

    pub(super) fn names(&self) -> Vec<String> {
        self.tensors
            .iter()
            .map(|tensor| tensor.name.clone())
            .collect()
    }
}

/// Why a tensor of a type not read here is refused.
fn unread(tensor: &Tensor) -> String {
    format!(
        "tensor `{}` has GGUF type {}, which is not read",
        tensor.name, tensor.kind
    )
}

/// Whether the file at `path` starts as a GGUF file does.
pub(super) fn is_gguf(path: &str) -> bool {
    let mut magic = [0; 4];
    std::fs::File::open(path).is_ok_and(|mut file| file.read_exact(&mut magic).is_ok())
        && magic == MAGIC
}

/// A header that was read, with the path, the length and the time of
/// change of its file.
type Kept = (String, u64, Option<std::time::SystemTime>, Arc<Gguf>);

/// The headers kept. A model is one file or a few, and each header names
/// every token of the model, so reading it for every tensor would take
/// longer than reading the tensors.
static HEADERS: Mutex<Vec<Kept>> = Mutex::new(Vec::new());
const KEPT_HEADERS: usize = 8;

/// The header of the file at `path`.
pub(super) fn open(path: &str) -> Outcome<Arc<Gguf>> {
    let failed = |error: std::io::Error| format!("cannot open `{path}`: {error}");
    let file = std::fs::File::open(path).map_err(failed)?;
    let about = file.metadata().map_err(failed)?;
    let (size, changed) = (about.len(), about.modified().ok());
    let headers = || {
        HEADERS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    if let Some(kept) = headers()
        .iter()
        .find(|kept| kept.0 == path && kept.1 == size && kept.2 == changed && changed.is_some())
    {
        return Ok(Arc::clone(&kept.3));
    }
    let read = Gguf::read(BufReader::with_capacity(1 << 20, file), size)
        .map_err(|error| format!("`{path}` {error}"))?;
    let read = Arc::new(read);
    let mut headers = headers();
    headers.retain(|kept| kept.0 != path);
    if headers.len() == KEPT_HEADERS {
        headers.remove(0);
    }
    headers.push((path.to_string(), size, changed, Arc::clone(&read)));
    Ok(read)
}

/// The value named `key` in the file at `path`.
pub(super) fn entry(path: &str, key: &str) -> Outcome<Entry> {
    match open(path)?.entries.get(key) {
        Some(Entry::Other(why)) => Err(format!("value `{key}` of `{path}` {why}")),
        Some(entry) => Ok(entry.clone()),
        None => Err(format!("`{path}` has no value `{key}`")),
    }
}

/// The tensor `name` of the file at `path` and its bytes.
fn read_tensor(path: &str, name: &str) -> Outcome<(Tensor, Vec<u8>)> {
    let header = open(path)?;
    let tensor = header.tensor(path, name)?;
    if kind_of(tensor.kind).is_none() {
        return Err(unread(tensor));
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(tensor.bytes)
        .map_err(|_| format!("there is not enough memory to load tensor `{name}`"))?;
    let failed = |error: std::io::Error| format!("cannot read `{path}`: {error}");
    let mut file = std::fs::File::open(path).map_err(failed)?;
    file.seek(SeekFrom::Start(tensor.start)).map_err(failed)?;
    file.take(tensor.bytes as u64)
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    if bytes.len() != tensor.bytes {
        return Err(format!("`{path}` ends inside tensor `{name}`"));
    }
    Ok((tensor.clone(), bytes))
}

/// The layout of the tensor `name` of the file at `path`, which must be a
/// packed matrix.
pub(super) fn packed_layout(path: &str, name: &str) -> Outcome<Layout> {
    let header = open(path)?;
    let tensor = header.tensor(path, name)?;
    match (kind_of(tensor.kind), &tensor.shape[..]) {
        (Some(Kind::Packed(format)), &[rows, inner]) => {
            Layout::new(format, rows, inner).map_err(|error| format!("tensor `{name}`: {error}"))
        }
        (None, _) => Err(unread(tensor)),
        _ => Err(format!(
            "tensor `{name}` of shape {:?} is not a packed matrix; load it as floats",
            tensor.shape
        )),
    }
}

/// The tensor `name` of the file at `path` as a packed matrix.
pub(super) fn load_packed(path: &str, name: &str) -> Outcome<(Layout, Box<[i32]>)> {
    // What is not a packed matrix is refused before its bytes are read.
    let layout = packed_layout(path, name)?;
    let (_, bytes) = read_tensor(path, name)?;
    let words = layout
        .pack(&bytes)
        .map_err(|error| format!("tensor `{name}`: {error}"))?;
    Ok((layout, words))
}

/// The tensor `name` of the file at `path`: the safetensors name of its
/// dtype, its shape and its bytes. A packed tensor gives the `float32`
/// elements it stands for.
pub(super) fn load_plain(path: &str, name: &str) -> Outcome<(&'static str, Vec<usize>, Vec<u8>)> {
    let (tensor, bytes) = read_tensor(path, name)?;
    match kind_of(tensor.kind) {
        Some(Kind::Plain(dtype, _)) => Ok((dtype, tensor.shape, bytes)),
        Some(Kind::Packed(format)) => {
            let inner = tensor.shape[tensor.shape.len() - 1];
            let rows = tensor.shape[..tensor.shape.len() - 1].iter().product();
            let elements = Layout::new(format, rows, inner)
                .and_then(|layout| Ok((layout, layout.pack(&bytes)?)))
                .and_then(|(layout, words)| layout.unpack(&words))
                .map_err(|error| format!("tensor `{name}`: {error}"))?;
            let bytes = elements
                .iter()
                .flat_map(|element| element.to_le_bytes())
                .collect();
            Ok(("F32", tensor.shape, bytes))
        }
        None => Err(unread(&tensor)),
    }
}

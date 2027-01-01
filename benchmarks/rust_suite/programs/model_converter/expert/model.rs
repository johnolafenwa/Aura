//! An opened model: its files, its tensors and its metadata.

use crate::error::{self, Result};
use crate::floats;
use crate::json;
use crate::kinds::{count_numbers, Kind};
use memmap2::Mmap;
use std::fmt::Write;
use std::fs::File;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Safetensors,
    Gguf,
}

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Format::Safetensors => "safetensors",
            Format::Gguf => "gguf",
        }
    }

    /// The format that the end of a file's name says, and the name without it.
    pub fn of(name: &str) -> Result<(Format, &str)> {
        if let Some(stem) = name.strip_suffix(".safetensors") {
            Ok((Format::Safetensors, stem))
        } else if let Some(stem) = name.strip_suffix(".gguf") {
            Ok((Format::Gguf, stem))
        } else {
            Err(error::unsupported(format!("{name}: unknown format")))
        }
    }
}

/// A file that is mapped into memory.
pub struct Input {
    pub name: String,
    pub data: Mmap,
}

impl Input {
    pub fn open(folder: &Path, name: &str) -> Result<Input> {
        let failed = |_| error::io(name);
        let file = File::open(path_in(folder, name)).map_err(failed)?;
        // SAFETY: the inputs of a command are not changed while it runs. New files
        // are written under other names and then renamed.
        let data = unsafe { Mmap::map(&file) }.map_err(failed)?;
        Ok(Input {
            name: name.to_owned(),
            data,
        })
    }
}

/// Where the file of a name is. A name is always taken as relative.
pub fn path_in(folder: &Path, name: &str) -> std::path::PathBuf {
    let mut path = folder.as_os_str().to_owned();
    path.push("/");
    path.push(name);
    path.into()
}

/// Reads a whole text file.
pub fn read_text(folder: &Path, name: &str) -> Result<String> {
    std::fs::read_to_string(path_in(folder, name)).map_err(|_| error::io(name))
}

/// A tensor in a file.
#[derive(Debug, Clone)]
pub struct Tensor {
    pub name: String,
    pub kind: Kind,
    pub shape: Vec<u64>,
    /// The place of its file in the model.
    pub file: usize,
    /// Where its data starts in the file.
    pub start: usize,
}

impl Tensor {
    pub fn count(&self) -> u64 {
        count_numbers(&self.shape).expect("the shape was checked when it was read")
    }

    pub fn bytes(&self) -> u64 {
        self.kind.bytes(self.count())
    }
}

pub struct Model {
    pub format: Format,
    pub files: Vec<Input>,
    pub tensors: Vec<Tensor>,
    pub metadata: Metadata,
}

impl Model {
    pub fn data(&self, tensor: &Tensor) -> &[u8] {
        &self.files[tensor.file].data[tensor.start..][..tensor.bytes() as usize]
    }

    /// The bytes of `count` numbers of a tensor from place `at` on, in whole blocks.
    pub fn piece(&self, tensor: &Tensor, at: u64, count: usize) -> &[u8] {
        let start = tensor.kind.bytes(at) as usize;
        let length = tensor.kind.bytes(count as u64) as usize;
        &self.data(tensor)[start..][..length]
    }

    /// Reads numbers of a tensor from place `at` on, which starts a block.
    pub fn read(&self, tensor: &Tensor, at: u64, numbers: &mut [f32]) {
        let data = self.piece(tensor, at, numbers.len());
        floats::decode(tensor.kind, data, numbers);
    }

    pub fn check_scales(&self, tensor: &Tensor) -> Result<()> {
        if floats::scales_are_finite(tensor.kind, self.data(tensor)) {
            return Ok(());
        }
        let file = &self.files[tensor.file].name;
        Err(error::corrupt(
            file,
            format!("bad scale in {}", tensor.name),
        ))
    }
}

/// The type of a value in the metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueType {
    U8,
    I8,
    U16,
    I16,
    U32,
    I32,
    F32,
    Bool,
    Str,
    U64,
    I64,
    F64,
}

impl ValueType {
    const ALL: [(u32, ValueType, &'static str); 12] = [
        (0, ValueType::U8, "u8"),
        (1, ValueType::I8, "i8"),
        (2, ValueType::U16, "u16"),
        (3, ValueType::I16, "i16"),
        (4, ValueType::U32, "u32"),
        (5, ValueType::I32, "i32"),
        (6, ValueType::F32, "f32"),
        (7, ValueType::Bool, "bool"),
        (8, ValueType::Str, "str"),
        (10, ValueType::U64, "u64"),
        (11, ValueType::I64, "i64"),
        (12, ValueType::F64, "f64"),
    ];

    /// The number of an array in a GGUF file.
    pub const ARRAY: u32 = 9;

    pub fn from_number(number: u32) -> Option<ValueType> {
        ValueType::ALL
            .iter()
            .find(|entry| entry.0 == number)
            .map(|entry| entry.1)
    }

    pub fn from_name(name: &str) -> Option<ValueType> {
        ValueType::ALL
            .iter()
            .find(|entry| entry.2 == name)
            .map(|entry| entry.1)
    }

    fn entry(self) -> &'static (u32, ValueType, &'static str) {
        ValueType::ALL
            .iter()
            .find(|entry| entry.1 == self)
            .expect("the table has every type")
    }

    pub fn number(self) -> u32 {
        self.entry().0
    }

    pub fn name(self) -> &'static str {
        self.entry().2
    }

    /// The smallest number of bytes that an item has in a file.
    pub fn width(self) -> usize {
        match self {
            ValueType::U8 | ValueType::I8 | ValueType::Bool => 1,
            ValueType::U16 | ValueType::I16 => 2,
            ValueType::U32 | ValueType::I32 | ValueType::F32 => 4,
            ValueType::Str | ValueType::U64 | ValueType::I64 | ValueType::F64 => 8,
        }
    }

    /// The smallest and the largest number of an integer type, as far as 64 signed
    /// bits hold them.
    pub fn limits(self) -> Option<(i64, i64)> {
        Some(match self {
            ValueType::U8 => (0, u8::MAX.into()),
            ValueType::I8 => (i8::MIN.into(), i8::MAX.into()),
            ValueType::U16 => (0, u16::MAX.into()),
            ValueType::I16 => (i16::MIN.into(), i16::MAX.into()),
            ValueType::U32 => (0, u32::MAX.into()),
            ValueType::I32 => (i32::MIN.into(), i32::MAX.into()),
            ValueType::U64 => (0, i64::MAX),
            ValueType::I64 => (i64::MIN, i64::MAX),
            _ => return None,
        })
    }
}

/// The items of a value. Floats are kept as bits, so that values are the same only if
/// their bits are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Items {
    Signed(Vec<i64>),
    Unsigned(Vec<u64>),
    Float(Vec<u32>),
    Double(Vec<u64>),
    Bool(Vec<bool>),
    Text(Vec<String>),
}

/// A value in the metadata: one item, or an array of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Value {
    pub item_type: ValueType,
    pub is_array: bool,
    pub items: Items,
}

impl Value {
    fn single(item_type: ValueType, items: Items) -> Value {
        Value {
            item_type,
            is_array: false,
            items,
        }
    }

    pub fn text(text: impl Into<String>) -> Value {
        Value::single(ValueType::Str, Items::Text(vec![text.into()]))
    }

    pub fn u32(number: u32) -> Value {
        Value::single(ValueType::U32, Items::Unsigned(vec![number.into()]))
    }

    pub fn bool(value: bool) -> Value {
        Value::single(ValueType::Bool, Items::Bool(vec![value]))
    }

    /// The nearest float32. A zero is stored as a positive one.
    pub fn f32(real: f64) -> Value {
        let nearest = real as f32;
        let bits = if nearest == 0.0 { 0 } else { nearest.to_bits() };
        Value::single(ValueType::F32, Items::Float(vec![bits]))
    }

    /// An integer that is in the range of its type.
    pub fn integer(item_type: ValueType, number: i64) -> Value {
        let items = match item_type {
            ValueType::I8 | ValueType::I16 | ValueType::I32 | ValueType::I64 => {
                Items::Signed(vec![number])
            }
            _ => Items::Unsigned(vec![number as u64]),
        };
        Value::single(item_type, items)
    }

    pub fn texts(texts: Vec<String>) -> Value {
        Value {
            item_type: ValueType::Str,
            is_array: true,
            items: Items::Text(texts),
        }
    }

    pub fn i32s(numbers: Vec<i64>) -> Value {
        Value {
            item_type: ValueType::I32,
            is_array: true,
            items: Items::Signed(numbers),
        }
    }

    /// A single integer that is not negative, of any integer type.
    pub fn as_count(&self) -> Option<u64> {
        if self.is_array {
            return None;
        }
        match &self.items {
            Items::Signed(numbers) => numbers.first().and_then(|&number| number.try_into().ok()),
            Items::Unsigned(numbers) => numbers.first().copied(),
            _ => None,
        }
    }

    pub fn as_text(&self) -> Option<&str> {
        match &self.items {
            Items::Text(texts) if !self.is_array => texts.first().map(String::as_str),
            _ => None,
        }
    }

    pub fn len(&self) -> usize {
        match &self.items {
            Items::Signed(items) => items.len(),
            Items::Unsigned(items) => items.len(),
            Items::Float(items) => items.len(),
            Items::Double(items) => items.len(),
            Items::Bool(items) => items.len(),
            Items::Text(items) => items.len(),
        }
    }

    fn write_item(&self, out: &mut String, at: usize) {
        /// More characters of a text than these are not shown.
        const SHOWN: usize = 60;
        match &self.items {
            Items::Signed(items) => write!(out, "{}", items[at]).expect("a String takes all"),
            Items::Unsigned(items) => write!(out, "{}", items[at]).expect("a String takes all"),
            Items::Float(items) => out.push_str(&scientific(f32::from_bits(items[at]).into(), 6)),
            Items::Double(items) => out.push_str(&scientific(f64::from_bits(items[at]), 6)),
            Items::Bool(items) => out.push_str(if items[at] { "true" } else { "false" }),
            Items::Text(items) => match items[at].char_indices().nth(SHOWN) {
                Some((end, _)) => {
                    json::write_quoted(out, &items[at][..end]);
                    out.push_str("...");
                }
                None => json::write_quoted(out, &items[at]),
            },
        }
    }

    /// The type and the value as `keys` shows them.
    pub fn show(&self) -> String {
        const SHOWN: usize = 4;
        let mut out = self.item_type.name().to_owned();
        if !self.is_array {
            out.push(' ');
            self.write_item(&mut out, 0);
            return out;
        }
        let count = self.len();
        out.push_str(&format!("[{count}]"));
        for at in 0..count.min(SHOWN) {
            out.push_str(if at == 0 { " " } else { ", " });
            self.write_item(&mut out, at);
        }
        if count > SHOWN {
            out.push_str(", ...");
        }
        out
    }
}

/// A number with an exponent of a sign and at least two digits.
pub fn scientific(number: f64, digits: usize) -> String {
    if !number.is_finite() {
        return if number.is_nan() {
            "nan".to_owned()
        } else {
            format!("{number}")
        };
    }
    let text = format!("{number:.digits$e}");
    let (number, exponent) = text.split_once('e').expect("the format has an exponent");
    let (sign, exponent) = match exponent.strip_prefix('-') {
        Some(exponent) => ('-', exponent),
        None => ('+', exponent),
    };
    format!("{number}e{sign}{exponent:0>2}")
}

/// Keys with their values, in order.
#[derive(Debug, Clone, Default)]
pub struct Metadata {
    pub keys: Vec<(String, Value)>,
}

impl Metadata {
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.keys
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    }

    /// Replaces the value of a key in its place, or adds the key at the end.
    pub fn set(&mut self, key: &str, value: Value) {
        match self.keys.iter_mut().find(|(name, _)| name == key) {
            Some((_, old)) => *old = value,
            None => self.keys.push((key.to_owned(), value)),
        }
    }

    pub fn remove(&mut self, key: &str) {
        self.keys.retain(|(name, _)| name != key);
    }
}

/// A tensor of a new file as its header describes it.
pub struct Entry<'a> {
    pub name: &'a str,
    pub kind: Kind,
    pub shape: &'a [u64],
    pub bytes: u64,
}

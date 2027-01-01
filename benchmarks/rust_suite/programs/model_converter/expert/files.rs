//! New model files: how tensors are divided over them, and how they are written.

use crate::error::{self, Result};
use crate::gguf;
use crate::json;
use crate::kinds::Kind;
use crate::model::{path_in, Entry, Format, Metadata, Value, ValueType};
use crate::open::{part_name, INDEX_ENDING};
use crate::safetensors;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

const MOST_FILES: usize = 65535;

/// A tensor of a new model.
#[derive(Debug, Clone)]
pub struct NewTensor {
    pub name: String,
    pub kind: Kind,
    pub shape: Vec<u64>,
    /// The size of its data.
    pub bytes: u64,
}

/// What a new model is made of.
pub struct Target<'a> {
    pub name: &'a str,
    pub tensors: &'a [NewTensor],
    pub metadata: Metadata,
    /// The alignment of a GGUF file.
    pub alignment: u64,
    /// The largest sum of the sizes of the tensors in a file.
    pub shard: Option<u64>,
}

pub struct NewFile {
    pub name: String,
    /// The places of its tensors in the model, in their order in the model.
    pub tensors: std::ops::Range<usize>,
    /// The same places in the order of the data.
    data_order: Vec<usize>,
    header: Vec<u8>,
    pub bytes: u64,
}

pub struct NewFiles {
    format: Format,
    pub files: Vec<NewFile>,
    alignment: u64,
    /// The name and the text of the index.
    index: Option<(String, String)>,
}

impl NewFiles {
    /// Divides the tensors over files and makes the headers.
    pub fn plan(target: Target) -> Result<NewFiles> {
        let (format, stem) = Format::of(target.name)?;
        let ranges = divide(target.tensors, target.shard);
        let count = ranges.len();
        if count > MOST_FILES {
            return Err(error::plan(target.name, "has too many files"));
        }
        let mut files = Vec::with_capacity(count);
        for (place, tensors) in ranges.into_iter().enumerate() {
            let name = if count == 1 {
                target.name.to_owned()
            } else {
                part_name(stem, place + 1, count, format)
            };
            let file = match format {
                Format::Safetensors => safetensors_file(&target, name, tensors),
                Format::Gguf => gguf_file(&target, name, tensors, place, count),
            };
            files.push(file);
        }
        let index = (format == Format::Safetensors && count > 1).then(|| {
            let name = format!("{stem}{INDEX_ENDING}");
            (name, index_text(target.tensors, &files))
        });
        Ok(NewFiles {
            format,
            files,
            alignment: match format {
                Format::Safetensors => 1,
                Format::Gguf => target.alignment,
            },
            index,
        })
    }

    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|file| file.bytes).sum()
    }

    /// Writes all files. `write_data` gives the data of the tensor at a place of the
    /// model to the function that it gets. No file has its name before all are complete.
    pub fn write(
        &self,
        folder: &Path,
        mut write_data: impl FnMut(usize, &mut Output) -> Result<()>,
    ) -> Result<()> {
        let part = |file: &NewFile| path_in(folder, &format!("{}.part", file.name));
        let mut buffer = vec![0; ROOM + MOST_SPACE];
        let written = self.files.iter().try_for_each(|file| {
            let mut output = Output::create(&part(file), &file.name, &mut buffer)?;
            self.write_file(file, &mut output, &mut write_data)?;
            output.flush(output.waiting)
        });
        let renamed = written.and_then(|()| {
            self.files.iter().try_for_each(|file| {
                fs::rename(part(file), path_in(folder, &file.name))
                    .map_err(|_| error::io(&file.name))
            })
        });
        if let Err(error) = renamed {
            for file in &self.files {
                // Most of these files may not be there.
                let _ = fs::remove_file(part(file));
            }
            return Err(error);
        }
        if let Some((name, text)) = &self.index {
            fs::write(path_in(folder, name), text).map_err(|_| error::io(name))?;
        }
        Ok(())
    }

    fn write_file(
        &self,
        file: &NewFile,
        output: &mut Output,
        write_data: &mut impl FnMut(usize, &mut Output) -> Result<()>,
    ) -> Result<()> {
        output.write(&file.header)?;
        for &tensor in &file.data_order {
            write_data(tensor, output)?;
            if self.format == Format::Gguf {
                output.pad(self.alignment)?;
            }
        }
        Ok(())
    }
}

/// Files are written in pieces of this size, which start at a multiple of it, so that
/// the system keeps them in large pages.
const ROOM: usize = 1 << 19;
/// The most bytes that are asked for at once.
pub const MOST_SPACE: usize = 1 << 18;

/// A file that is written, with its name for errors.
pub struct Output<'a> {
    file: File,
    name: &'a str,
    /// The bytes that were written.
    written: u64,
    /// Bytes that wait. The buffer has room for `MOST_SPACE` behind `ROOM`.
    buffer: &'a mut [u8],
    waiting: usize,
}

impl<'a> Output<'a> {
    fn create(path: &Path, name: &'a str, buffer: &'a mut [u8]) -> Result<Output<'a>> {
        let file = File::create(path).map_err(|_| error::io(name))?;
        Ok(Output {
            file,
            name,
            written: 0,
            buffer,
            waiting: 0,
        })
    }

    /// The next bytes of the file, for the caller to fill. There are at most
    /// `MOST_SPACE`.
    pub fn space(&mut self, count: usize) -> Result<&mut [u8]> {
        if self.waiting >= ROOM {
            self.flush(ROOM)?;
        }
        let start = self.waiting;
        self.waiting += count;
        Ok(&mut self.buffer[start..self.waiting])
    }

    /// Adds bytes that are there already.
    pub fn write(&mut self, bytes: &[u8]) -> Result<()> {
        bytes.chunks(MOST_SPACE / 4).try_for_each(|piece| {
            self.space(piece.len())?.copy_from_slice(piece);
            Ok(())
        })
    }

    /// Writes the first `count` bytes that wait.
    fn flush(&mut self, count: usize) -> Result<()> {
        self.file
            .write_all(&self.buffer[..count])
            .map_err(|_| error::io(self.name))?;
        self.buffer.copy_within(count..self.waiting, 0);
        self.waiting -= count;
        self.written += count as u64;
        Ok(())
    }

    /// Writes zeros up to a multiple of the alignment.
    fn pad(&mut self, alignment: u64) -> Result<()> {
        let length = self.written + self.waiting as u64;
        let missing = length.next_multiple_of(alignment) - length;
        self.space(missing as usize)?.fill(0);
        Ok(())
    }
}

/// The tensors of each file.
fn divide(tensors: &[NewTensor], shard: Option<u64>) -> Vec<std::ops::Range<usize>> {
    let most = shard.unwrap_or(u64::MAX);
    let mut ranges = Vec::new();
    let mut start = 0;
    let mut sum: u64 = 0;
    for (place, tensor) in tensors.iter().enumerate() {
        if place > start && sum.saturating_add(tensor.bytes) > most {
            ranges.push(start..place);
            start = place;
            sum = 0;
        }
        sum = sum.saturating_add(tensor.bytes);
    }
    ranges.push(start..tensors.len());
    ranges
}

fn entries<'a>(tensors: &'a [NewTensor], order: &[usize]) -> Vec<Entry<'a>> {
    order
        .iter()
        .map(|&place| {
            let tensor = &tensors[place];
            Entry {
                name: &tensor.name,
                kind: tensor.kind,
                shape: &tensor.shape,
                bytes: tensor.bytes,
            }
        })
        .collect()
}

fn safetensors_file(target: &Target, name: String, tensors: std::ops::Range<usize>) -> NewFile {
    let rank = |kind: Kind| {
        [Kind::F32, Kind::BF16, Kind::F16]
            .iter()
            .position(|&k| k == kind)
    };
    let mut data_order: Vec<usize> = tensors.clone().collect();
    data_order.sort_by_key(|&place| {
        let tensor = &target.tensors[place];
        (rank(tensor.kind).unwrap_or(3), tensor.name.as_str())
    });
    let header = safetensors::header(&target.metadata, &entries(target.tensors, &data_order));
    let data: u64 = target.tensors[tensors.clone()]
        .iter()
        .map(|t| t.bytes)
        .sum();
    NewFile {
        name,
        tensors,
        data_order,
        bytes: header.len() as u64 + data,
        header,
    }
}

fn gguf_file(
    target: &Target,
    name: String,
    tensors: std::ops::Range<usize>,
    place: usize,
    count: usize,
) -> NewFile {
    let mut metadata = if place == 0 {
        target.metadata.clone()
    } else {
        Metadata::default()
    };
    if count > 1 {
        let mut set = |key: &str, value_type, number: usize| {
            metadata.set(key, Value::integer(value_type, number as i64));
        };
        set("split.no", ValueType::U16, place);
        set("split.count", ValueType::U16, count);
        set("split.tensors.count", ValueType::I32, target.tensors.len());
    }
    let data_order: Vec<usize> = tensors.clone().collect();
    let table = entries(target.tensors, &data_order);
    let header = gguf::header(&metadata, &table, target.alignment);
    let data: u64 = table
        .iter()
        .map(|entry| entry.bytes.next_multiple_of(target.alignment))
        .sum();
    NewFile {
        name,
        tensors,
        data_order,
        bytes: header.len() as u64 + data,
        header,
    }
}

/// The index of a safetensors model in several files.
fn index_text(tensors: &[NewTensor], files: &[NewFile]) -> String {
    let mut listed: Vec<(&str, &str)> = Vec::with_capacity(tensors.len());
    for file in files {
        let own_name = &file.name[file.name.rfind('/').map_or(0, |at| at + 1)..];
        listed.extend(
            tensors[file.tensors.clone()]
                .iter()
                .map(|tensor| (tensor.name.as_str(), own_name)),
        );
    }
    listed.sort();
    let total: u64 = tensors.iter().map(|tensor| tensor.bytes).sum();
    let mut text = format!(
        "{{\n  \"metadata\": {{\n    \"total_size\": {total}\n  }},\n  \"weight_map\": {{\n"
    );
    for (at, (tensor, file)) in listed.iter().enumerate() {
        let comma = if at + 1 < listed.len() { "," } else { "" };
        let (tensor, file) = (json::quoted(tensor), json::quoted(file));
        writeln!(text, "    {tensor}: {file}{comma}").expect("a String takes all");
    }
    text.push_str("  }\n}\n");
    text
}

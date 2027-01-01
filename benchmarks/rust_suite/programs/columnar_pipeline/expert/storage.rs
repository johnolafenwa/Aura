//! Columnar files: writing a table, opening one and reading its chunks.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::bytes::{pack, packed_len, put_text, unpack_bits, ByteReader};
use crate::compress::{compress, decompress};
use crate::date;
use crate::encoding::{
    decode_ints, decode_texts, encode_ints, encode_texts, BITS, DICTIONARY, PLAIN,
};
use crate::error::{Error, Result};
use crate::value::{
    Block, Column, Data, Field, Picked, Rows, Schema, Slice, Table, Texts, Type, Values, NO_ROW,
};

const MAGIC: &[u8; 8] = b"ACOLFMT1";
const END_MAGIC: &[u8; 8] = b"ACOLEND1";
/// The footer's length, its checksum and the end magic.
const TAIL_LEN: u64 = 16;
/// The bytes of the smallest and largest text that the footer keeps.
const TEXT_LIMIT: usize = 16;
/// The most rows that a reader makes room for before it has seen them.
const MAX_RESERVED: usize = 1 << 24;

/// A file that `open` has checked. Its chunks are read when a pipeline runs.
#[derive(Debug)]
pub struct StoredTable {
    pub path: PathBuf,
    pub schema: Schema,
    pub groups: Vec<GroupInfo>,
}

#[derive(Debug)]
pub struct GroupInfo {
    pub rows: usize,
    pub chunks: Vec<ChunkInfo>,
}

#[derive(Debug)]
pub struct ChunkInfo {
    offset: u64,
    pub stored_len: u32,
    pub body_len: u32,
    pub encoding: u8,
    compressed: bool,
    pub nulls: u32,
    crc: u32,
    /// The smallest and largest value; none for `bool` and without values.
    pub range: Option<Range>,
}

#[derive(Debug)]
pub enum Range {
    Int {
        min: i64,
        max: i64,
    },
    /// The first bytes of the texts, and whether the largest was cut.
    Str {
        min: Vec<u8>,
        max: Vec<u8>,
        max_cut: bool,
    },
}

fn type_code(ty: Type) -> Result<u8> {
    match ty {
        Type::Int => Ok(1),
        Type::Dec => Ok(2),
        Type::Date => Ok(3),
        Type::Bool => Ok(4),
        Type::Str => Ok(5),
        Type::Float => Err(Error::Type),
    }
}

fn type_from_code(code: u8) -> Result<Type> {
    match code {
        1 => Ok(Type::Int),
        2 => Ok(Type::Dec),
        3 => Ok(Type::Date),
        4 => Ok(Type::Bool),
        5 => Ok(Type::Str),
        _ => Err(Error::Corrupt),
    }
}

/// The size of a written file.
pub struct Written {
    pub bytes: usize,
    pub groups: usize,
}

pub fn write_table(table: &Table, path: &Path, group_rows: usize) -> Result<Written> {
    let mut footer = Vec::new();
    footer.extend_from_slice(&(table.schema.len() as u16).to_le_bytes());
    for field in &table.schema {
        put_text(&mut footer, field.name.as_bytes());
        footer.push(type_code(field.ty)?);
    }
    let groups = table.rows.div_ceil(group_rows);
    footer.extend_from_slice(&(groups as u32).to_le_bytes());

    let mut writer = Writer {
        file: MAGIC.to_vec(),
        body: Vec::new(),
        packed: Vec::new(),
    };
    for start in (0..table.rows).step_by(group_rows) {
        let count = group_rows.min(table.rows - start);
        footer.extend_from_slice(&(count as u32).to_le_bytes());
        for column in &table.columns {
            let chunk = writer.add(column, start, count);
            put_chunk_info(&mut footer, &chunk);
        }
    }
    let mut file = writer.file;

    file.extend_from_slice(&footer);
    file.extend_from_slice(&(footer.len() as u32).to_le_bytes());
    file.extend_from_slice(&crc32fast::hash(&footer).to_le_bytes());
    file.extend_from_slice(END_MAGIC);
    write_file(path, &file)?;
    Ok(Written {
        bytes: file.len(),
        groups,
    })
}

/// Writes a file, and leaves none behind when that fails.
pub fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    fs::write(path, bytes).map_err(|_| {
        // The error to report is that of the write.
        let _ = fs::remove_file(path);
        Error::Io
    })
}

/// The file so far, and buffers that chunks share.
struct Writer {
    file: Vec<u8>,
    body: Vec<u8>,
    packed: Vec<u8>,
}

impl Writer {
    /// Encodes some rows of a column and appends them to the file.
    fn add(&mut self, column: &Column, start: usize, count: usize) -> ChunkInfo {
        let body = &mut self.body;
        body.clear();
        let vector = column.read(Rows::Range { start, count });
        let valid = vector.valid.map(|valid| valid.to_slice(count).into_owned());
        let valid = valid.filter(|valid| valid.contains(&0));
        if let Some(valid) = &valid {
            pack(body, count, 1, |row| u64::from(valid[row]));
        }

        let mut encoding = PLAIN;
        let mut range = None;
        let present = match &vector.values {
            Values::Int(values) => {
                let values = present(values, valid.as_deref(), count);
                if !values.is_empty() {
                    let (code, min, max) = encode_ints(&values, body);
                    encoding = code;
                    range = Some(Range::Int { min, max });
                }
                values.len()
            }
            Values::Bool(values) => {
                let values = present(values, valid.as_deref(), count);
                if !values.is_empty() {
                    pack(body, values.len(), 1, |row| u64::from(values[row]));
                    encoding = BITS;
                }
                values.len()
            }
            Values::Str(values) => {
                let values = present(values, valid.as_deref(), count);
                if !values.is_empty() {
                    let cut = |text: &[u8]| text[..text.len().min(TEXT_LIMIT)].to_vec();
                    let (code, found) = encode_texts(&values, body, |min, max| Range::Str {
                        min: cut(min),
                        max: cut(max),
                        max_cut: max.len() > TEXT_LIMIT,
                    });
                    encoding = code;
                    range = Some(found);
                }
                values.len()
            }
            Values::Float(_) => unreachable!("the type is checked before"),
        };

        let compressed = compress(body, &mut self.packed);
        let stored = if compressed { &self.packed } else { body };
        let offset = self.file.len() as u64;
        self.file.extend_from_slice(stored);
        ChunkInfo {
            offset,
            stored_len: stored.len() as u32,
            body_len: self.body.len() as u32,
            encoding,
            compressed,
            nulls: (count - present) as u32,
            crc: crc32fast::hash(&self.file[offset as usize..]),
            range,
        }
    }
}

/// The values of the rows that have one.
fn present<'v, T: Copy>(
    values: &'v Slice<T>,
    valid: Option<&[u8]>,
    count: usize,
) -> std::borrow::Cow<'v, [T]> {
    let all = values.to_slice(count);
    match valid {
        None => all,
        Some(valid) => all
            .iter()
            .zip(valid)
            .filter(|(_, valid)| **valid != 0)
            .map(|(v, _)| *v)
            .collect(),
    }
}

fn put_chunk_info(footer: &mut Vec<u8>, chunk: &ChunkInfo) {
    footer.extend_from_slice(&chunk.offset.to_le_bytes());
    footer.extend_from_slice(&chunk.stored_len.to_le_bytes());
    footer.extend_from_slice(&chunk.body_len.to_le_bytes());
    footer.push(chunk.encoding);
    footer.push(u8::from(chunk.compressed));
    footer.extend_from_slice(&chunk.nulls.to_le_bytes());
    footer.extend_from_slice(&chunk.crc.to_le_bytes());
    match &chunk.range {
        None => {}
        Some(Range::Int { min, max }) => {
            footer.extend_from_slice(&min.to_le_bytes());
            footer.extend_from_slice(&max.to_le_bytes());
        }
        Some(Range::Str { min, max, max_cut }) => {
            put_text(footer, min);
            put_text(footer, max);
            footer.push(u8::from(*max_cut));
        }
    }
}

fn read_at(file: &mut File, offset: u64, length: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(length);
    read_into(file, offset, length, &mut bytes)?;
    Ok(bytes)
}

fn read_into(file: &mut File, offset: u64, length: usize, bytes: &mut Vec<u8>) -> Result<()> {
    bytes.clear();
    bytes.reserve(length);
    file.seek(SeekFrom::Start(offset))?;
    // A file that ends early is damaged.
    let read = file.by_ref().take(length as u64).read_to_end(bytes);
    check(read.is_ok_and(|read| read == length))
}

fn check(condition: bool) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(Error::Corrupt)
    }
}

fn flag(byte: u8) -> Result<bool> {
    check(byte <= 1)?;
    Ok(byte == 1)
}

impl StoredTable {
    /// Checks the ends of the file and reads its footer.
    pub fn open(path: PathBuf) -> Result<StoredTable> {
        let mut file = File::open(&path)?;
        let length = file.metadata()?.len();
        check(length >= MAGIC.len() as u64 + TAIL_LEN)?;
        check(read_at(&mut file, 0, MAGIC.len())? == MAGIC)?;

        let tail = read_at(&mut file, length - TAIL_LEN, TAIL_LEN as usize)?;
        let mut tail = ByteReader::new(&tail);
        let footer_len = tail.u32()?;
        let footer_crc = tail.u32()?;
        check(tail.take(END_MAGIC.len())? == END_MAGIC)?;
        let chunks_len = length - MAGIC.len() as u64 - TAIL_LEN;
        check(u64::from(footer_len) <= chunks_len)?;

        let footer_start = length - TAIL_LEN - u64::from(footer_len);
        let footer = read_at(&mut file, footer_start, footer_len as usize)?;
        check(crc32fast::hash(&footer) == footer_crc)?;

        let mut reader = ByteReader::new(&footer);
        let mut schema = Schema::new();
        for _ in 0..reader.u16()? {
            let name = std::str::from_utf8(reader.text()?).map_err(|_| Error::Corrupt)?;
            schema.push(Field {
                name: name.to_string(),
                ty: type_from_code(reader.u8()?)?,
            });
        }
        let mut groups = Vec::new();
        for _ in 0..reader.u32()? {
            let rows = reader.u32()? as usize;
            let mut chunks = Vec::with_capacity(schema.len());
            for field in &schema {
                let chunk = read_chunk_info(&mut reader, field.ty, rows)?;
                let end = chunk.offset.checked_add(u64::from(chunk.stored_len));
                check(end.is_some_and(|end| end <= footer_start))?;
                chunks.push(chunk);
            }
            groups.push(GroupInfo { rows, chunks });
        }
        check(reader.is_empty())?;
        Ok(StoredTable {
            path,
            schema,
            groups,
        })
    }

    pub fn rows(&self) -> usize {
        self.groups.iter().map(|group| group.rows).sum()
    }

    /// Reads the chunks of the columns that are `needed` in the given groups.
    /// `on_chunk` is called for each. Of the other columns nothing is read.
    pub fn read(
        &self,
        groups: &[&GroupInfo],
        needed: &[bool],
        mut on_chunk: impl FnMut(),
    ) -> Result<Vec<Column>> {
        let mut file = File::open(&self.path)?;
        let rows = groups.iter().map(|group| group.rows).sum();
        let mut columns: Vec<Option<ColumnReader>> = Vec::with_capacity(self.schema.len());
        for (field, needed) in self.schema.iter().zip(needed) {
            columns.push(needed.then(|| ColumnReader::new(field.ty, rows)));
        }
        let mut stored = Vec::new();
        for group in groups {
            for (column, chunk) in columns.iter_mut().zip(&group.chunks) {
                if let Some(column) = column {
                    on_chunk();
                    read_into(
                        &mut file,
                        chunk.offset,
                        chunk.stored_len as usize,
                        &mut stored,
                    )?;
                    column.add(&mut stored, chunk, group.rows)?;
                }
            }
        }
        let unread = || Column::new(Data::Unread, None);
        Ok(columns
            .into_iter()
            .map(|c| c.map_or_else(unread, ColumnReader::finish))
            .collect())
    }

    pub fn read_all(&self) -> Result<Vec<Column>> {
        self.read_all_but_decode(&vec![true; self.schema.len()])
    }

    /// Reads and checks all chunks, but decodes only the columns whose values
    /// are `wanted`.
    pub fn read_all_but_decode(&self, wanted: &[bool]) -> Result<Vec<Column>> {
        let groups: Vec<&GroupInfo> = self.groups.iter().collect();
        let columns = self.read(&groups, wanted, || {})?;
        let mut file = File::open(&self.path)?;
        let mut stored = Vec::new();
        for group in groups {
            let unwanted = group
                .chunks
                .iter()
                .zip(wanted)
                .filter(|(_, wanted)| !**wanted);
            for (chunk, _) in unwanted {
                read_into(
                    &mut file,
                    chunk.offset,
                    chunk.stored_len as usize,
                    &mut stored,
                )?;
                check(crc32fast::hash(&stored) == chunk.crc)?;
            }
        }
        Ok(columns)
    }
}

fn read_chunk_info(reader: &mut ByteReader, ty: Type, rows: usize) -> Result<ChunkInfo> {
    let mut chunk = ChunkInfo {
        offset: reader.u64()?,
        stored_len: reader.u32()?,
        body_len: reader.u32()?,
        encoding: reader.u8()?,
        compressed: flag(reader.u8()?)?,
        nulls: reader.u32()?,
        crc: reader.u32()?,
        range: None,
    };
    check(chunk.nulls as usize <= rows)?;
    if rows > chunk.nulls as usize {
        chunk.range = match ty {
            Type::Int | Type::Dec | Type::Date => Some(Range::Int {
                min: reader.i64()?,
                max: reader.i64()?,
            }),
            Type::Str => Some(Range::Str {
                min: reader.text()?.to_vec(),
                max: reader.text()?.to_vec(),
                max_cut: flag(reader.u8()?)?,
            }),
            Type::Bool | Type::Float => None,
        };
    }
    Ok(chunk)
}

/// Collects the chunks of one column.
struct ColumnReader {
    values: ReaderValues,
    /// Empty until a chunk has nulls. Texts use `NO_ROW` instead.
    valid: Vec<u8>,
    rows: usize,
    /// How many rows to make room for.
    capacity: usize,
    ty: Type,
}

enum ReaderValues {
    Int(Vec<i64>),
    Bool(Vec<u8>),
    /// Without row numbers, every row has its own text.
    Str {
        texts: Texts,
        picked: Option<Picked>,
    },
}

impl ColumnReader {
    fn new(ty: Type, rows: usize) -> Self {
        // A damaged footer may name any number of rows. Unpacking may write a
        // little more than there are.
        let capacity = rows.min(MAX_RESERVED) + 8;
        let values = match ty {
            Type::Bool => ReaderValues::Bool(Vec::with_capacity(capacity)),
            Type::Str => ReaderValues::Str {
                texts: Texts::default(),
                picked: None,
            },
            _ => ReaderValues::Int(Vec::with_capacity(capacity)),
        };
        ColumnReader {
            values,
            valid: Vec::new(),
            rows: 0,
            capacity,
            ty,
        }
    }

    /// Checks one chunk and adds its rows. This may keep the stored bytes and
    /// leave another buffer.
    fn add(&mut self, stored: &mut Vec<u8>, chunk: &ChunkInfo, rows: usize) -> Result<()> {
        check(crc32fast::hash(stored) == chunk.crc)?;
        let mut unpacked = None;
        if chunk.compressed {
            unpacked = Some(decompress(stored, chunk.body_len as usize)?);
        } else {
            check(chunk.stored_len == chunk.body_len)?;
        }
        let body = unpacked.as_ref().unwrap_or(stored);

        let mut reader = ByteReader::new(body);
        let count = rows - chunk.nulls as usize;
        let mut valid = Vec::new();
        if chunk.nulls > 0 {
            unpack_bits(reader.take(packed_len(rows, 1))?, rows, &mut valid)?;
            check(valid.iter().map(|bit| usize::from(*bit)).sum::<usize>() == count)?;
        }
        check(count > 0 || chunk.encoding == PLAIN)?;
        match &mut self.values {
            ReaderValues::Int(values) => {
                if count > 0 {
                    decode_ints(chunk.encoding, &mut reader, count, values)?;
                    check(self.ty != Type::Date || date::all_in_range(&values[self.rows..]))?;
                }
                spread(values, self.rows, &valid, count, 0);
            }
            ReaderValues::Bool(values) => {
                if count > 0 {
                    check(chunk.encoding == BITS)?;
                    unpack_bits(reader.take(packed_len(count, 1))?, count, values)?;
                }
                spread(values, self.rows, &valid, count, 0);
            }
            ReaderValues::Str { texts, picked } => {
                let start = body.len() - reader.rest().len();
                let first = texts.spans().len();
                let body = unpacked.unwrap_or_else(|| std::mem::take(stored));
                if chunk.encoding == DICTIONARY || chunk.nulls > 0 || picked.is_some() {
                    picked.get_or_insert_with(|| {
                        let mut rows: Vec<u32> = Vec::with_capacity(self.capacity);
                        rows.extend(0..self.rows as u32);
                        Picked {
                            rows,
                            has_missing: false,
                        }
                    });
                }
                let mut unused = Vec::new();
                let entries = picked
                    .as_mut()
                    .map_or(&mut unused, |picked| &mut picked.rows);
                if count > 0 {
                    texts.add(body, |body, texts| {
                        let mut reader = ByteReader::new(&body[start..]);
                        decode_texts(chunk.encoding, &mut reader, count, texts, entries)?;
                        check(reader.is_empty())
                    })?;
                } else {
                    check(start == body.len())?;
                }
                if let Some(picked) = picked {
                    if chunk.encoding != DICTIONARY {
                        picked.rows.extend(first as u32..(first + count) as u32);
                    }
                    if chunk.nulls > 0 {
                        picked.has_missing = true;
                        spread(&mut picked.rows, self.rows, &valid, count, NO_ROW);
                    }
                }
                self.rows += rows;
                return Ok(());
            }
        }
        if chunk.nulls > 0 || !self.valid.is_empty() {
            self.valid.resize(self.rows, 1);
            valid.resize(rows, 1);
            self.valid.extend_from_slice(&valid);
        }
        self.rows += rows;
        check(reader.is_empty())
    }

    fn finish(self) -> Column {
        let data = match self.values {
            ReaderValues::Int(values) => Data::Int(values),
            ReaderValues::Bool(values) => Data::Bool(values),
            ReaderValues::Str { texts, picked } => {
                let block = Rc::new(Block {
                    data: Data::Str(texts),
                    valid: None,
                });
                return Column {
                    block,
                    picked: picked.map(Rc::new),
                };
            }
        };
        Column::new(data, (!self.valid.is_empty()).then_some(self.valid))
    }
}

/// Moves the `count` values from `start` on to the rows where `valid` is 1, if
/// there is such a mask.
fn spread<T: Copy>(values: &mut Vec<T>, start: usize, valid: &[u8], mut count: usize, null: T) {
    if valid.is_empty() {
        return;
    }
    values.resize(start + valid.len(), null);
    let values = &mut values[start..];
    // From the end, no value is overwritten before it has moved.
    for row in (0..valid.len()).rev() {
        if valid[row] == 1 {
            count -= 1;
            values[row] = values[count];
        } else {
            values[row] = null;
        }
    }
}

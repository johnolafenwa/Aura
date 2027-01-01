//! Columnar files: writing a table, opening one and reading its chunks.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::ops::Range as Rows;
use std::path::{Path, PathBuf};

use crate::bytes::{crc32, pack, packed_len, put_text, put_varint, unpack, ByteReader};
use crate::compress::{compress, decompress};
use crate::date;
use crate::encoding::{decode_ints, decode_texts, encode_ints, encode_texts, BITS, PLAIN};
use crate::error::{Error, Result};
use crate::value::{Column, Field, Schema, Table, Type};

const MAGIC: &[u8; 8] = b"ACOLFMT1";
const END_MAGIC: &[u8; 8] = b"ACOLEND1";
/// The footer's length, its checksum and the end magic.
const TAIL_LEN: u64 = 16;
/// The bytes of the smallest and largest text that the footer keeps.
const TEXT_LIMIT: usize = 16;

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

    let mut file = MAGIC.to_vec();
    for start in (0..table.rows).step_by(group_rows) {
        let end = start.saturating_add(group_rows).min(table.rows);
        footer.extend_from_slice(&((end - start) as u32).to_le_bytes());
        for column in &table.columns {
            let chunk = write_chunk(column, start..end, &mut file);
            put_chunk_info(&mut footer, &chunk);
        }
    }

    file.extend_from_slice(&footer);
    file.extend_from_slice(&(footer.len() as u32).to_le_bytes());
    file.extend_from_slice(&crc32(&footer).to_le_bytes());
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

/// Encodes some rows of a column and appends them to the file.
fn write_chunk(column: &Column, rows: Rows<usize>, file: &mut Vec<u8>) -> ChunkInfo {
    let mut body = Vec::new();
    let mut encoding = PLAIN;
    let mut range = None;
    let count = match column {
        Column::Int(values) => {
            let values = put_presence(&mut body, &values[rows.clone()]);
            if let (Some(min), Some(max)) = (values.iter().min(), values.iter().max()) {
                range = Some(Range::Int {
                    min: *min,
                    max: *max,
                });
                encoding = encode_ints(&values, &mut body);
            }
            values.len()
        }
        Column::Bool(values) => {
            let values = put_presence(&mut body, &values[rows.clone()]);
            if !values.is_empty() {
                pack(&mut body, values.iter().map(|v| u64::from(*v)), 1);
                encoding = BITS;
            }
            values.len()
        }
        Column::Str(values) => {
            let values: Vec<Option<&str>> =
                values[rows.clone()].iter().map(Option::as_deref).collect();
            let values = put_presence(&mut body, &values);
            if let (Some(min), Some(max)) = (values.iter().min(), values.iter().max()) {
                let cut = |text: &str| text.as_bytes()[..text.len().min(TEXT_LIMIT)].to_vec();
                let max_cut = max.len() > TEXT_LIMIT;
                range = Some(Range::Str {
                    min: cut(min),
                    max: cut(max),
                    max_cut,
                });
                encoding = encode_texts(&values, &mut body);
            }
            values.len()
        }
        Column::Float(_) | Column::Unread => unreachable!("the type is checked before"),
    };

    let packed = compress(&body);
    let compressed = 8 * packed.len() <= 7 * body.len();
    let stored = if compressed { &packed } else { &body };
    let offset = file.len() as u64;
    file.extend_from_slice(stored);
    ChunkInfo {
        offset,
        stored_len: stored.len() as u32,
        body_len: body.len() as u32,
        encoding,
        compressed,
        nulls: (rows.len() - count) as u32,
        crc: crc32(stored),
        range,
    }
}

/// Writes the bitmap of the rows that have a value, if some do not, and gives
/// the values.
fn put_presence<T: Copy>(body: &mut Vec<u8>, values: &[Option<T>]) -> Vec<T> {
    let present: Vec<T> = values.iter().copied().flatten().collect();
    if present.len() < values.len() {
        pack(body, values.iter().map(|v| u64::from(v.is_some())), 1);
    }
    present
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
            put_varint(footer, min.len() as u64);
            footer.extend_from_slice(min);
            put_varint(footer, max.len() as u64);
            footer.extend_from_slice(max);
            footer.push(u8::from(*max_cut));
        }
    }
}

fn read_at(file: &mut File, offset: u64, length: usize) -> Result<Vec<u8>> {
    let mut bytes = vec![0; length];
    file.seek(SeekFrom::Start(offset))?;
    // A file that ends early is damaged.
    file.read_exact(&mut bytes).map_err(|_| Error::Corrupt)?;
    Ok(bytes)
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
        check(crc32(&footer) == footer_crc)?;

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
    /// `on_chunk` is called for each.
    pub fn read<'a>(
        &self,
        groups: impl IntoIterator<Item = &'a GroupInfo>,
        needed: &[bool],
        mut on_chunk: impl FnMut(),
    ) -> Result<Vec<Column>> {
        let mut file = File::open(&self.path)?;
        let empty = |(field, needed): (&Field, &bool)| {
            if *needed {
                Column::new(field.ty)
            } else {
                Column::Unread
            }
        };
        let mut columns: Vec<Column> = self.schema.iter().zip(needed).map(empty).collect();
        for group in groups {
            let chunks = self.schema.iter().zip(&group.chunks);
            for (column, (field, chunk)) in columns.iter_mut().zip(chunks) {
                if !matches!(column, Column::Unread) {
                    on_chunk();
                    read_chunk(&mut file, chunk, field.ty, group.rows, column)?;
                }
            }
        }
        Ok(columns)
    }

    pub fn read_all(&self) -> Result<Vec<Column>> {
        self.read(&self.groups, &vec![true; self.schema.len()], || {})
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

/// Reads and checks one chunk and adds its rows to the column.
fn read_chunk(
    file: &mut File,
    chunk: &ChunkInfo,
    ty: Type,
    rows: usize,
    column: &mut Column,
) -> Result<()> {
    let stored = read_at(file, chunk.offset, chunk.stored_len as usize)?;
    check(crc32(&stored) == chunk.crc)?;
    let body = if chunk.compressed {
        decompress(&stored, chunk.body_len as usize)?
    } else {
        check(chunk.stored_len == chunk.body_len)?;
        stored
    };

    let mut reader = ByteReader::new(&body);
    let count = rows - chunk.nulls as usize;
    let presence = if chunk.nulls > 0 {
        let bitmap = reader.take(packed_len(rows, 1))?;
        let present = unpack(&mut ByteReader::new(bitmap), rows, 1)?;
        check(present.iter().sum::<u64>() == count as u64)?;
        Some(present)
    } else {
        None
    };
    if count > 0 {
        match column {
            Column::Int(out) => {
                let values = decode_ints(chunk.encoding, &mut reader, count)?;
                check(ty != Type::Date || values.iter().all(|day| date::is_in_range(*day)))?;
                add_values(out, values, presence);
            }
            Column::Bool(out) => {
                check(chunk.encoding == BITS)?;
                let values = unpack(&mut reader, count, 1)?
                    .into_iter()
                    .map(|bit| bit == 1);
                add_values(out, values, presence);
            }
            Column::Str(out) => {
                let values = decode_texts(chunk.encoding, &mut reader, count)?;
                add_values(out, values, presence);
            }
            Column::Float(_) | Column::Unread => unreachable!("files hold no such column"),
        }
    } else {
        check(chunk.encoding == PLAIN)?;
        match column {
            Column::Int(out) => out.resize(out.len() + rows, None),
            Column::Bool(out) => out.resize(out.len() + rows, None),
            Column::Str(out) => out.resize(out.len() + rows, None),
            Column::Float(_) | Column::Unread => unreachable!("files hold no such column"),
        }
    }
    check(reader.is_empty())
}

/// Adds the values, with a null for every row that the bitmap leaves out.
fn add_values<T>(
    out: &mut Vec<Option<T>>,
    values: impl IntoIterator<Item = T>,
    presence: Option<Vec<u64>>,
) {
    let mut values = values.into_iter();
    match presence {
        None => out.extend(values.map(Some)),
        Some(present) => {
            out.extend(
                present
                    .into_iter()
                    .map(|bit| if bit == 1 { values.next() } else { None }),
            );
        }
    }
}

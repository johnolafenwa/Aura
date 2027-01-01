//! Segment files: chunks of points and a footer that says what they hold.

use crate::bytes::{put_string, put_u32, put_varint, put_zigzag, Reader};
use crate::chunk::{self, CHUNK_POINTS};
use crate::error::{Fault, Result};
use crate::points::{Points, Summary, ValueSummary};
use std::fs::{self, File};
use std::os::unix::fs::FileExt;
use std::path::Path;

const START: &[u8; 8] = b"XTSEG001";
const END: &[u8; 8] = b"XTSEGEND";

/// Where a chunk is, and what its points are like.
#[derive(Clone, Copy)]
pub struct ChunkPlace {
    pub segment: u64,
    pub offset: u64,
    pub length: usize,
    pub crc: u32,
    pub summary: Summary,
}

/// A chunk of a run's metric.
pub struct Entry {
    pub run: u64,
    pub metric: String,
    pub place: ChunkPlace,
}

/// A segment in use.
pub struct Segment {
    pub number: u64,
    pub size: u64,
    file: File,
}

impl Segment {
    /// Opens a segment and reads what it holds from its footer.
    pub fn open(path: &Path, number: u64) -> Result<(Segment, Vec<Entry>)> {
        let data = fs::read(path)?;
        let entries = read_footer(&data, number)?;
        let segment = Segment {
            number,
            size: data.len() as u64,
            file: File::open(path)?,
        };
        Ok((segment, entries))
    }

    pub fn read_chunk(&self, place: &ChunkPlace) -> Result<Points> {
        let mut body = vec![0; place.length];
        self.file.read_exact_at(&mut body, place.offset)?;
        if crc32fast::hash(&body) != place.crc {
            return Err(Fault::Corrupt);
        }
        let mut reader = Reader::new(&body);
        let points = chunk::decode(&mut reader)?;
        if !reader.is_empty() || points.len() as u64 != place.summary.points {
            return Err(Fault::Corrupt);
        }
        Ok(points)
    }
}

/// Collects the chunks of a new segment.
pub struct Writer {
    number: u64,
    data: Vec<u8>,
    pub entries: Vec<Entry>,
    pub points: u64,
}

impl Writer {
    pub fn new(number: u64) -> Writer {
        Writer {
            number,
            data: START.to_vec(),
            entries: Vec::new(),
            points: 0,
        }
    }

    /// Adds points of a metric, cut into chunks.
    pub fn add(&mut self, run: u64, metric: &str, points: &Points) {
        for (steps, values) in points.pieces(CHUNK_POINTS) {
            let offset = self.data.len();
            chunk::encode(&mut self.data, steps, values);
            let body = &self.data[offset..];
            let place = ChunkPlace {
                segment: self.number,
                offset: offset as u64,
                length: body.len(),
                crc: crc32fast::hash(body),
                summary: Summary::of(steps, values),
            };
            self.points += place.summary.points;
            self.entries.push(Entry {
                run,
                metric: metric.to_string(),
                place,
            });
        }
    }

    /// Writes the segment, and gives it with its chunks.
    pub fn finish(mut self, path: &Path) -> Result<(Segment, Vec<Entry>)> {
        let mut footer = Vec::new();
        put_varint(&mut footer, self.entries.len() as u64);
        for entry in &self.entries {
            put_entry(&mut footer, entry);
        }
        self.data.extend_from_slice(&footer);
        put_u32(&mut self.data, footer.len() as u32);
        put_u32(&mut self.data, crc32fast::hash(&footer));
        self.data.extend_from_slice(END);
        fs::write(path, &self.data)?;
        let segment = Segment {
            number: self.number,
            size: self.data.len() as u64,
            file: File::open(path)?,
        };
        Ok((segment, self.entries))
    }
}

fn put_entry(out: &mut Vec<u8>, entry: &Entry) {
    let summary = &entry.place.summary;
    put_varint(out, entry.run);
    put_string(out, &entry.metric);
    put_varint(out, entry.place.length as u64);
    put_u32(out, entry.place.crc);
    for number in [
        summary.points,
        summary.nans,
        summary.first_step,
        summary.last_step,
    ] {
        put_varint(out, number);
    }
    if let Some(values) = &summary.values {
        put_varint(out, values.first_step);
        put_varint(out, values.last_step);
        for units in [values.first, values.last, values.min, values.max] {
            put_zigzag(out, units);
        }
        out.extend_from_slice(&values.sum.to_le_bytes());
    }
}

fn read_footer(data: &[u8], segment: u64) -> Result<Vec<Entry>> {
    let rest = data.strip_prefix(START).ok_or(Fault::Corrupt)?;
    let rest = rest.strip_suffix(END).ok_or(Fault::Corrupt)?;
    let (rest, tail) = rest.split_last_chunk::<8>().ok_or(Fault::Corrupt)?;
    let mut tail = Reader::new(tail);
    let size = tail.u32()? as usize;
    let crc = tail.u32()?;
    let start = rest.len().checked_sub(size).ok_or(Fault::Corrupt)?;
    let (bodies, footer) = rest.split_at(start);
    if crc32fast::hash(footer) != crc {
        return Err(Fault::Corrupt);
    }

    let mut reader = Reader::new(footer);
    let mut left = bodies.len();
    let mut entries = Vec::new();
    for _ in 0..reader.varint()? {
        let offset = (START.len() + bodies.len() - left) as u64;
        let entry = read_entry(&mut reader, segment, offset)?;
        left = left.checked_sub(entry.place.length).ok_or(Fault::Corrupt)?;
        entries.push(entry);
    }
    if left > 0 || !reader.is_empty() {
        return Err(Fault::Corrupt);
    }
    Ok(entries)
}

fn read_entry(reader: &mut Reader, segment: u64, offset: u64) -> Result<Entry> {
    let run = reader.varint()?;
    let metric = reader.string()?;
    let length = reader.size()?;
    let crc = reader.u32()?;
    let (points, nans) = (reader.varint()?, reader.varint()?);
    let (first_step, last_step) = (reader.varint()?, reader.varint()?);
    if !(1..=CHUNK_POINTS as u64).contains(&points) || nans > points || first_step > last_step {
        return Err(Fault::Corrupt);
    }
    let values = if nans < points {
        Some(ValueSummary {
            first_step: reader.varint()?,
            last_step: reader.varint()?,
            first: reader.zigzag()?,
            last: reader.zigzag()?,
            min: reader.zigzag()?,
            max: reader.zigzag()?,
            sum: reader.array().map(i128::from_le_bytes)?,
        })
    } else {
        None
    };
    let summary = Summary {
        points,
        nans,
        first_step,
        last_step,
        values,
    };
    let place = ChunkPlace {
        segment,
        offset,
        length,
        crc,
        summary,
    };
    Ok(Entry { run, metric, place })
}

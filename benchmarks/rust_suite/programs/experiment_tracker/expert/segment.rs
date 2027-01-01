//! Segment files: chunks of points and a footer that says what they hold.

use crate::bytes::{put_string, put_u32, put_varint, put_zigzag, Reader};
use crate::chunk::{self, Encoder, CHUNK_POINTS};
use crate::error::{Fault, Result};
use crate::points::{Points, Summary, ValueSummary};
use memmap2::Mmap;
use std::fs::{self, File};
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

/// A segment in use. Its chunks are read from the file where they are needed.
pub struct Segment {
    pub number: u64,
    data: Mmap,
}

fn map(path: &Path) -> Result<Mmap> {
    let file = File::open(path)?;
    // SAFETY: a store has its directory for itself, and it never changes a segment.
    Ok(unsafe { Mmap::map(&file)? })
}

impl Segment {
    /// Opens a segment and reads what it holds from its footer.
    pub fn open(path: &Path, number: u64) -> Result<(Segment, Vec<Entry>)> {
        let data = map(path)?;
        let entries = read_footer(&data, number)?;
        Ok((Segment { number, data }, entries))
    }

    pub fn size(&self) -> u64 {
        self.data.len() as u64
    }

    /// The bytes of a chunk, once its checksum is right.
    pub fn body(&self, place: &ChunkPlace) -> Result<&[u8]> {
        let start = place.offset as usize;
        let body = self
            .data
            .get(start..start + place.length)
            .ok_or(Fault::Corrupt)?;
        if crc32fast::hash(body) != place.crc {
            return Err(Fault::Corrupt);
        }
        Ok(body)
    }

    /// Adds the points of a chunk to others.
    pub fn read_chunk(
        &self,
        place: &ChunkPlace,
        points: &mut Points,
        with_nans: bool,
        packed: &mut Vec<u64>,
    ) -> Result<()> {
        let mut reader = Reader::new(self.body(place)?);
        let start = points.len();
        chunk::decode(&mut reader, points, with_nans, packed)?;
        let nans = if with_nans { 0 } else { place.summary.nans };
        let count = place.summary.points - nans;
        if !reader.is_empty() || (points.len() - start) as u64 != count {
            return Err(Fault::Corrupt);
        }
        Ok(())
    }
}

/// Collects the chunks of a new segment.
pub struct Writer<'a> {
    number: u64,
    encoder: &'a mut Encoder,
    data: Vec<u8>,
    /// Written while the chunks come, without their number.
    footer: Vec<u8>,
    places: Vec<ChunkPlace>,
    pub points: u64,
}

impl<'a> Writer<'a> {
    pub fn new(number: u64, encoder: &'a mut Encoder) -> Writer<'a> {
        Writer {
            number,
            encoder,
            data: START.to_vec(),
            footer: Vec::new(),
            places: Vec::new(),
            points: 0,
        }
    }

    /// Adds points of a metric, cut into chunks. If there is just one, `known` is about it.
    pub fn add(&mut self, run: u64, metric: &str, points: &Points, known: Option<Summary>) {
        let known = known.filter(|_| points.len() <= CHUNK_POINTS);
        let values = points.values.chunks(CHUNK_POINTS);
        for (steps, values) in points.steps.chunks(CHUNK_POINTS).zip(values) {
            let offset = self.data.len();
            self.encoder.encode(&mut self.data, steps, values);
            let summary = known.unwrap_or_else(|| Summary::of(steps, values));
            let crc = crc32fast::hash(&self.data[offset..]);
            self.finish_chunk(run, metric, offset, crc, summary);
        }
    }

    /// Adds a chunk that was written before. Equal points always make equal bytes.
    pub fn add_body(&mut self, run: u64, metric: &str, body: &[u8], crc: u32, summary: Summary) {
        let offset = self.data.len();
        self.data.extend_from_slice(body);
        self.finish_chunk(run, metric, offset, crc, summary);
    }

    fn finish_chunk(&mut self, run: u64, metric: &str, offset: usize, crc: u32, summary: Summary) {
        let place = ChunkPlace {
            segment: self.number,
            offset: offset as u64,
            length: self.data.len() - offset,
            crc,
            summary,
        };
        put_entry(&mut self.footer, run, metric, &place);
        self.points += summary.points;
        self.places.push(place);
    }

    /// Writes the segment, and gives it with the places of its chunks in the order they came.
    pub fn finish(mut self, path: &Path) -> Result<(Segment, Vec<ChunkPlace>)> {
        let start = self.data.len();
        put_varint(&mut self.data, self.places.len() as u64);
        self.data.extend_from_slice(&self.footer);
        let footer = &self.data[start..];
        let (size, crc) = (footer.len() as u32, crc32fast::hash(footer));
        put_u32(&mut self.data, size);
        put_u32(&mut self.data, crc);
        self.data.extend_from_slice(END);
        fs::write(path, &self.data)?;
        let segment = Segment {
            number: self.number,
            data: map(path)?,
        };
        Ok((segment, self.places))
    }
}

fn put_entry(out: &mut Vec<u8>, run: u64, metric: &str, place: &ChunkPlace) {
    let summary = &place.summary;
    put_varint(out, run);
    put_string(out, metric);
    put_varint(out, place.length as u64);
    put_u32(out, place.crc);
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

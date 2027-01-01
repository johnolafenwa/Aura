//! The directory of the store: catalog, log, segments and artefacts.

use crate::bytes::{put_u32, put_varint, Reader};
use crate::changes::{self, put_points, Op};
use crate::chunk::{Encoder, CHUNK_POINTS};
use crate::error::{Fault, Result};
use crate::points::Points;
use crate::segment::{ChunkPlace, Segment, Writer};
use crate::tracker::{Series, Tracker};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::rc::Rc;

const CATALOG: &[u8; 8] = b"XTCAT001";
const LOG: &[u8; 8] = b"XTLOG001";
/// The bytes of the log before its records.
const LOG_START: usize = 12;
/// Records are written at last when they have this many bytes.
const MOST_DUE: usize = 1 << 18;

pub struct Store {
    directory: PathBuf,
    pub tracker: Tracker,
    segments: Vec<Segment>,
    next_segment: u64,
    pub epoch: u32,
    log: File,
    log_size: u64,
    encoder: Encoder,
    /// Records that are not written yet.
    records_due: Vec<u8>,
    cache: RefCell<Cache>,
    /// What opening found in the log.
    pub records: u64,
    pub dropped: u64,
}

/// The series that was read last, without its `nan`s. Expressions often ask for several
/// statistics of one.
#[derive(Default)]
struct Cache {
    /// The first chunk of the series and how many points it has.
    key: Option<(u64, u64, u64)>,
    points: Rc<Points>,
    packed: Vec<u64>,
}

/// Points that a series holds itself or that were read from segments.
pub enum Loaded<'a> {
    Held(&'a Points),
    Read(Rc<Points>),
}

impl Deref for Loaded<'_> {
    type Target = Points;

    fn deref(&self) -> &Points {
        match self {
            Loaded::Held(points) => points,
            Loaded::Read(points) => points,
        }
    }
}

/// What `gc` removed.
#[derive(Default)]
pub struct Garbage {
    pub objects: u64,
    pub segments: u64,
    pub bytes: u64,
}

/// What a catalog file holds.
struct Catalog {
    epoch: u32,
    tracker: Tracker,
    next_segment: u64,
    segments: Vec<u64>,
}

impl Store {
    pub fn open(directory: &Path) -> Result<Store> {
        fs::create_dir_all(directory)?;
        let catalog = match fs::read(directory.join("catalog.bin")) {
            Ok(data) => read_catalog(&data)?,
            Err(error) if error.kind() == ErrorKind::NotFound => Catalog {
                epoch: 0,
                tracker: Tracker::new(),
                next_segment: 1,
                segments: Vec::new(),
            },
            Err(error) => return Err(error.into()),
        };
        let mut tracker = catalog.tracker;
        let mut segments = Vec::new();
        for number in catalog.segments {
            let (segment, entries) = Segment::open(&segment_path(directory, number), number)?;
            for entry in entries {
                tracker.add_chunk(entry.run, entry.metric, entry.place)?;
            }
            segments.push(segment);
        }

        let path = directory.join("log.bin");
        let data = match fs::read(&path) {
            Ok(data) => data,
            Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(error.into()),
        };
        let mut store = Store {
            directory: directory.to_path_buf(),
            tracker,
            segments,
            next_segment: catalog.next_segment,
            epoch: catalog.epoch,
            log: OpenOptions::new().append(true).create(true).open(path)?,
            log_size: data.len() as u64,
            encoder: Encoder::default(),
            records_due: Vec::new(),
            cache: RefCell::default(),
            records: 0,
            dropped: 0,
        };
        if data.len() < LOG_START {
            store.empty_log()?;
            return Ok(store);
        }
        let mut start = Reader::new(&data[LOG.len()..]);
        let epoch = start.u32()?;
        if !data.starts_with(LOG) || epoch > store.epoch {
            return Err(Fault::Corrupt);
        }
        if epoch < store.epoch {
            store.empty_log()?;
        } else {
            store.replay(&data)?;
        }
        Ok(store)
    }

    /// Does the changes of the log, and cuts it where a record is not whole.
    fn replay(&mut self, data: &[u8]) -> Result<()> {
        let mut at = LOG_START;
        let mut packed = Vec::new();
        while let Some(body) = record(&data[at..]) {
            let mut reader = Reader::new(body);
            while !reader.is_empty() {
                self.tracker.apply(Op::decode(&mut reader, &mut packed)?)?;
            }
            at += 8 + body.len();
            self.records += 1;
        }
        self.dropped = (data.len() - at) as u64;
        if self.dropped > 0 {
            self.log.set_len(at as u64)?;
            self.log_size = at as u64;
        }
        Ok(())
    }

    fn empty_log(&mut self) -> Result<()> {
        let mut start = LOG.to_vec();
        put_u32(&mut start, self.epoch);
        self.log.set_len(0)?;
        self.log.write_all(&start)?;
        self.log_size = start.len() as u64;
        Ok(())
    }

    /// Writes a change to the log and then does it.
    pub fn commit(&mut self, mut ops: Vec<Op>) -> Result<()> {
        let start = self.start_record();
        for op in &mut ops {
            op.encode(&mut self.records_due, &mut self.encoder);
        }
        self.finish_record(start);
        self.flush()?;
        for op in ops {
            self.tracker.apply(op)?;
        }
        Ok(())
    }

    /// The change that adds points to metrics of a run, whose names ascend. It is written with
    /// the next change or `flush`.
    pub fn log_points(&mut self, run: u64, metrics: &[(&str, &Points)]) -> Result<()> {
        let start = self.start_record();
        for (name, points) in metrics {
            put_points(&mut self.records_due, run, name, points, &mut self.encoder);
        }
        self.finish_record(start);
        for (name, points) in metrics {
            self.tracker.log_points(run, name, points)?;
        }
        if self.records_due.len() > MOST_DUE {
            self.flush()?;
        }
        Ok(())
    }

    /// Hands all changes to the operating system.
    pub fn flush(&mut self) -> Result<()> {
        if !self.records_due.is_empty() {
            let written = self.log.write_all(&self.records_due);
            self.log_size += self.records_due.len() as u64;
            self.records_due.clear();
            written?;
        }
        Ok(())
    }

    /// Makes room for the start of a record, and gives its position.
    fn start_record(&mut self) -> usize {
        let start = self.records_due.len();
        self.records_due.extend_from_slice(&[0; 8]);
        start
    }

    fn finish_record(&mut self, start: usize) {
        let (head, body) = self.records_due[start..].split_at_mut(8);
        if body.is_empty() {
            self.records_due.truncate(start);
            return;
        }
        head[..4].copy_from_slice(&(body.len() as u32).to_le_bytes());
        head[4..].copy_from_slice(&crc32fast::hash(body).to_le_bytes());
    }

    fn segment(&self, number: u64) -> Result<&Segment> {
        let position = self
            .segments
            .binary_search_by_key(&number, |segment| segment.number);
        position
            .map(|position| &self.segments[position])
            .map_err(|_| Fault::Corrupt)
    }

    /// Reads points of a series from some of its chunks, and adds the recent ones.
    fn read(
        &self,
        series: &Series,
        chunks: &[ChunkPlace],
        with_nans: bool,
        points: &mut Points,
        packed: &mut Vec<u64>,
    ) -> Result<()> {
        for place in chunks {
            self.segment(place.segment)?
                .read_chunk(place, points, with_nans, packed)?;
        }
        let start = points.len();
        points.append(&series.recent.steps, &series.recent.values);
        if !with_nans && series.recent_summary.is_some_and(|known| known.nans > 0) {
            points.remove_nans(start);
        }
        Ok(())
    }

    /// All points of a series.
    pub fn points<'a>(&self, series: &'a Series) -> Result<Loaded<'a>> {
        if series.chunks.is_empty() {
            return Ok(Loaded::Held(&series.recent));
        }
        if series.summary.nans == 0 {
            return self.good_points(series);
        }
        let mut points = Points::with_capacity(series.summary.points as usize);
        let packed = &mut self.cache.borrow_mut().packed;
        self.read(series, &series.chunks, true, &mut points, packed)?;
        Ok(Loaded::Read(Rc::new(points)))
    }

    /// The points of a series that are not `nan`.
    pub fn good_points<'a>(&self, series: &'a Series) -> Result<Loaded<'a>> {
        if series.chunks.is_empty() && series.summary.nans == 0 {
            return Ok(Loaded::Held(&series.recent));
        }
        let mut cache = self.cache.borrow_mut();
        let cache = &mut *cache;
        // A series without chunks has no key of its own.
        let first = series.chunks.first();
        let key = first.map(|place| (place.segment, place.offset, series.summary.points));
        if key.is_none() || cache.key != key {
            cache.key = None;
            // Uses the memory again unless somebody still has the points.
            if Rc::get_mut(&mut cache.points).is_none() {
                cache.points = Rc::default();
            }
            if let Some(points) = Rc::get_mut(&mut cache.points) {
                points.clear();
                self.read(series, &series.chunks, false, points, &mut cache.packed)?;
            }
            cache.key = key;
        }
        Ok(Loaded::Read(Rc::clone(&cache.points)))
    }

    /// Writes the points that are not in a segment to a new one, and a new catalog.
    /// Gives the number of points and the size of the segment.
    pub fn checkpoint(&mut self) -> Result<(u64, u64)> {
        let mut encoder = std::mem::take(&mut self.encoder);
        let mut writer = Writer::new(self.next_segment, &mut encoder);
        for run in self.tracker.runs.values() {
            for (name, series) in &run.metrics {
                add_recent(&mut writer, run.id, name, series);
            }
        }
        let result = self.save(writer, false);
        self.encoder = encoder;
        result
    }

    /// The same with all points, so that the older segments are not needed.
    pub fn compact(&mut self) -> Result<(u64, u64)> {
        let mut encoder = std::mem::take(&mut self.encoder);
        let mut writer = Writer::new(self.next_segment, &mut encoder);
        let result = self
            .add_all(&mut writer)
            .and_then(|()| self.save(writer, true));
        self.encoder = encoder;
        result
    }

    /// Adds all points. Chunks that stay as they are get copied.
    fn add_all(&self, writer: &mut Writer) -> Result<()> {
        let mut points = Points::default();
        let mut packed = Vec::new();
        for run in self.tracker.runs.values() {
            for (name, series) in &run.metrics {
                let full = |place: &ChunkPlace| place.summary.points as usize == CHUNK_POINTS;
                let mut same = series.chunks.iter().take_while(|place| full(place)).count();
                if same + 1 == series.chunks.len() && series.recent.is_empty() {
                    same += 1;
                }
                let (same, others) = series.chunks.split_at(same);
                for place in same {
                    let body = self.segment(place.segment)?.body(place)?;
                    writer.add_body(run.id, name, body, place.crc, place.summary);
                }
                if others.is_empty() {
                    add_recent(writer, run.id, name, series);
                } else {
                    points.clear();
                    self.read(series, others, true, &mut points, &mut packed)?;
                    writer.add(run.id, name, &points, None);
                }
            }
        }
        Ok(())
    }

    fn save(&mut self, writer: Writer, replaces: bool) -> Result<(u64, u64)> {
        let points = writer.points;
        let mut size = 0;
        let mut numbers = Vec::new();
        if !replaces {
            numbers.extend(self.segments.iter().map(|segment| segment.number));
        }
        let mut written = None;
        if points > 0 {
            let path = segment_path(&self.directory, self.next_segment);
            let (segment, places) = writer.finish(&path)?;
            numbers.push(segment.number);
            size = segment.size();
            written = Some((segment, places));
        }
        let next_segment = self.next_segment + u64::from(points > 0);
        self.write_catalog(self.epoch + 1, next_segment, &numbers)?;
        self.epoch += 1;
        self.next_segment = next_segment;
        self.empty_log()?;

        let old = if replaces {
            std::mem::take(&mut self.segments)
        } else {
            Vec::new()
        };
        let mut places = Vec::new();
        if let Some((segment, written)) = written {
            self.segments.push(segment);
            places = written;
        }
        // The chunks are in the order of the series.
        let mut places = places.into_iter();
        for series in self
            .tracker
            .runs
            .values_mut()
            .flat_map(|run| run.metrics.values_mut())
        {
            let mut left = series.recent.len() as u64;
            if replaces {
                series.chunks.clear();
                left = series.summary.points;
            }
            while left > 0 {
                let place = places.next().ok_or(Fault::Corrupt)?;
                left = left.saturating_sub(place.summary.points);
                series.chunks.push(place);
            }
            series.settle();
        }
        for segment in old {
            fs::remove_file(segment_path(&self.directory, segment.number))?;
        }
        Ok((points, size))
    }

    fn write_catalog(&self, epoch: u32, next_segment: u64, segments: &[u64]) -> Result<()> {
        let body = catalog_body(&self.tracker, next_segment, segments);
        let mut data = CATALOG.to_vec();
        put_u32(&mut data, epoch);
        put_u32(&mut data, body.len() as u32);
        put_u32(&mut data, crc32fast::hash(&body));
        data.extend_from_slice(&body);
        let path = self.directory.join("catalog.tmp");
        let mut file = File::create(&path)?;
        file.write_all(&data)?;
        file.sync_all()?;
        fs::rename(path, self.directory.join("catalog.bin"))?;
        Ok(())
    }

    pub fn segment_count(&self) -> usize {
        self.segments.len()
    }

    /// The paths of the segments in use.
    pub fn segment_paths(&self) -> Vec<PathBuf> {
        let numbers = self.segments.iter().map(|segment| segment.number);
        numbers
            .map(|number| segment_path(&self.directory, number))
            .collect()
    }

    /// The size of the segments in use.
    pub fn stored(&self) -> u64 {
        self.segments.iter().map(|segment| segment.size()).sum()
    }

    pub fn logged(&self) -> u64 {
        self.log_size
    }

    fn object_path(&self, hash: &[u8; 32]) -> PathBuf {
        let hash = hex(hash);
        self.directory
            .join("objects")
            .join(&hash[..2])
            .join(&hash[2..])
    }

    /// Keeps the contents of an artefact, if they are not there already.
    pub fn write_object(&self, hash: &[u8; 32], contents: &[u8]) -> Result<()> {
        let path = self.object_path(hash);
        let made = match File::create_new(&path) {
            Err(error) if error.kind() == ErrorKind::NotFound => {
                if let Some(directory) = path.parent() {
                    fs::create_dir_all(directory)?;
                }
                File::create_new(&path)
            }
            made => made,
        };
        match made {
            Ok(mut file) => file.write_all(contents)?,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    pub fn read_object(&self, hash: &[u8; 32]) -> Result<Vec<u8>> {
        let contents = fs::read(self.object_path(hash))?;
        if sha256(&contents) != *hash {
            return Err(Fault::Corrupt);
        }
        Ok(contents)
    }

    /// Removes the files of artefacts and segments that nothing uses.
    pub fn collect_garbage(&self) -> Result<Garbage> {
        let runs = self.tracker.runs.values();
        let versions = runs.flat_map(|run| run.artefacts.values().flatten());
        let objects: HashSet<PathBuf> = versions.map(|v| self.object_path(&v.hash)).collect();
        let segments: HashSet<PathBuf> = self.segment_paths().into_iter().collect();

        let mut garbage = Garbage::default();
        for directory in entries(&self.directory.join("objects"))? {
            for path in entries(&directory)? {
                if !objects.contains(&path) {
                    garbage.objects += 1;
                    garbage.bytes += remove(&path)?;
                }
            }
        }
        for path in entries(&self.directory)? {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            if is_segment_name(name) && !segments.contains(&path) {
                garbage.segments += 1;
                garbage.bytes += remove(&path)?;
            }
        }
        Ok(garbage)
    }
}

/// Adds the points of a series that are not in a segment.
fn add_recent(writer: &mut Writer, run: u64, name: &str, series: &Series) {
    match &series.recent_summary {
        Some(known) if !series.body.is_empty() => {
            writer.add_body(
                run,
                name,
                &series.body,
                crc32fast::hash(&series.body),
                *known,
            );
        }
        known => writer.add(run, name, &series.recent, *known),
    }
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

pub fn hex(hash: &[u8; 32]) -> String {
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn segment_path(directory: &Path, number: u64) -> PathBuf {
    directory.join(format!("segment-{number:06}.col"))
}

fn is_segment_name(name: &str) -> bool {
    let inner = name
        .strip_prefix("segment-")
        .and_then(|rest| rest.strip_suffix(".col"));
    inner.is_some_and(|digits| digits.len() >= 6 && digits.bytes().all(|b| b.is_ascii_digit()))
}

/// What is in a directory: nothing when it is not there.
fn entries(directory: &Path) -> Result<Vec<PathBuf>> {
    let found = match fs::read_dir(directory) {
        Ok(found) => found,
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(Vec::new());
        }
        Err(error) => return Err(error.into()),
    };
    let paths = found.map(|entry| entry.map(|entry| entry.path()));
    Ok(paths.collect::<io::Result<_>>()?)
}

/// Removes a file and gives its size.
fn remove(path: &Path) -> Result<u64> {
    let size = fs::metadata(path)?.len();
    fs::remove_file(path)?;
    Ok(size)
}

/// The body of the record at the start of `data`, if it is whole.
fn record(data: &[u8]) -> Option<&[u8]> {
    let mut reader = Reader::new(data);
    let size = reader.u32().ok()? as usize;
    let crc = reader.u32().ok()?;
    let body = reader.take(size).ok()?;
    (size > 0 && crc32fast::hash(body) == crc).then_some(body)
}

fn read_catalog(data: &[u8]) -> Result<Catalog> {
    let mut reader = Reader::new(data.strip_prefix(CATALOG).ok_or(Fault::Corrupt)?);
    let epoch = reader.u32()?;
    let size = reader.u32()? as usize;
    let crc = reader.u32()?;
    let body = reader.take(size)?;
    if !reader.is_empty() || crc32fast::hash(body) != crc {
        return Err(Fault::Corrupt);
    }
    let mut reader = Reader::new(body);
    let next_run = reader.varint()?;
    let next_segment = reader.varint()?;
    let segments = (0..reader.varint()?).map(|_| reader.varint());
    let segments = segments.collect::<Result<_>>()?;
    let mut tracker = Tracker::new();
    let mut packed = Vec::new();
    while !reader.is_empty() {
        tracker.apply(Op::decode(&mut reader, &mut packed)?)?;
    }
    if next_run < tracker.next_run {
        return Err(Fault::Corrupt);
    }
    tracker.next_run = next_run;
    Ok(Catalog {
        epoch,
        tracker,
        next_segment,
        segments,
    })
}

fn catalog_body(tracker: &Tracker, next_segment: u64, segments: &[u64]) -> Vec<u8> {
    let mut out = Vec::new();
    put_varint(&mut out, tracker.next_run);
    put_varint(&mut out, next_segment);
    put_varint(&mut out, segments.len() as u64);
    for number in segments {
        put_varint(&mut out, *number);
    }
    for name in &tracker.projects {
        changes::put_project(&mut out, name);
    }
    for run in tracker.runs.values() {
        changes::put_start(
            &mut out,
            run.id,
            run.project,
            run.parent,
            run.created,
            &run.name,
        );
        if !run.params.is_empty() {
            changes::put_params(&mut out, run.id, &run.params);
        }
        if !run.tags.is_empty() {
            changes::put_tags(&mut out, run.id, &run.tags);
        }
        for (name, versions) in &run.artefacts {
            for version in versions {
                changes::put_artefact(&mut out, run.id, name, version);
            }
        }
        if let Some(time) = run.ended {
            changes::put_end(&mut out, run.id, run.state, time);
        }
    }
    for (i, sweep) in tracker.sweeps.iter().enumerate() {
        changes::put_sweep(&mut out, sweep);
        for (k, trial) in sweep.trials.iter().enumerate() {
            if let Some(run) = trial.run {
                changes::put_trial(&mut out, i, k, run);
            }
        }
    }
    changes::put_clock(&mut out, tracker.clock);
    out
}

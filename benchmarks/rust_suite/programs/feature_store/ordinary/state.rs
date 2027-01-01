//! What the journal says: the definitions, and the files with their numbers.

use crate::binary::{self, Input};
use crate::error::{Error, Result};
use crate::parser;
use crate::registry::Registry;
use std::collections::BTreeMap;

/// A file of the store, by its name without the directory.
#[derive(Clone, Default)]
pub struct StoredFile {
    pub name: String,
    pub rows: usize,
    pub bytes: usize,
}

pub struct Batch {
    pub name: String,
    pub late: usize,
    /// Without rows there is no file, and its name is empty.
    pub file: StoredFile,
}

pub struct SourceState {
    pub batches: Vec<Batch>,
    /// The largest time of the events that are not late, -1 without events.
    pub watermark: i64,
}

pub struct OnlineFile {
    pub boundary: i64,
    pub epoch: u64,
    pub file: StoredFile,
}

pub struct ViewState {
    /// Rows are computed up to here. It is -1 when nothing is.
    pub boundary: i64,
    pub epoch: u64,
    /// The late events of so many batches count.
    pub absorbed: usize,
    pub parts: BTreeMap<i64, Vec<StoredFile>>,
    pub online: Option<OnlineFile>,
}

#[derive(Default)]
pub struct State {
    pub registry: Registry,
    pub sources: Vec<SourceState>,
    pub views: Vec<ViewState>,
    /// The served files of each service.
    pub services: Vec<Vec<StoredFile>>,
    /// The number of records so far.
    pub records: u64,
}

pub type Part = (i64, StoredFile);

/// A view by its name and version.
pub type ViewName = (String, i64);

pub enum Record {
    Apply(Vec<String>),
    Ingest {
        source: String,
        batch: Batch,
        watermark: i64,
    },
    Compute {
        view: ViewName,
        boundary: i64,
        parts: Vec<Part>,
    },
    Backfill {
        view: ViewName,
        first: i64,
        parts: Vec<Part>,
    },
    Compact {
        view: ViewName,
        parts: Vec<Part>,
    },
    Materialize {
        view: ViewName,
        boundary: i64,
        file: StoredFile,
    },
    Serve {
        service: String,
        file: StoredFile,
    },
}

const CHECKPOINT: u8 = 8;

impl SourceState {
    pub fn events(&self) -> usize {
        self.batches.iter().map(|batch| batch.file.rows).sum()
    }

    pub fn late(&self) -> usize {
        self.batches.iter().map(|batch| batch.late).sum()
    }
}

impl ViewState {
    pub fn files(&self) -> usize {
        self.parts.values().map(Vec::len).sum()
    }

    pub fn rows(&self) -> usize {
        self.parts.values().flatten().map(|file| file.rows).sum()
    }
}

fn write_sizes(out: &mut Vec<u8>, file: &StoredFile) {
    binary::write_varint(out, file.rows as u64);
    binary::write_varint(out, file.bytes as u64);
}

fn write_file(out: &mut Vec<u8>, file: &StoredFile) {
    binary::write_string(out, &file.name);
    write_sizes(out, file);
}

fn read_file(input: &mut Input) -> Result<StoredFile> {
    Ok(StoredFile {
        name: input.string()?.to_string(),
        rows: input.count()?,
        bytes: input.count()?,
    })
}

fn read_list<'a, T>(
    input: &mut Input<'a>,
    read: impl Fn(&mut Input<'a>) -> Result<T>,
) -> Result<Vec<T>> {
    let count = input.varint()?;
    (0..count).map(|_| read(input)).collect()
}

fn write_part(out: &mut Vec<u8>, partition: i64, file: &StoredFile) {
    binary::write_varint(out, partition as u64);
    write_file(out, file);
}

fn write_parts(out: &mut Vec<u8>, parts: &[Part]) {
    binary::write_varint(out, parts.len() as u64);
    for (partition, file) in parts {
        write_part(out, *partition, file);
    }
}

fn read_parts(input: &mut Input) -> Result<Vec<Part>> {
    read_list(input, |input| Ok((input.unsigned()?, read_file(input)?)))
}

fn write_view(out: &mut Vec<u8>, (name, version): &ViewName) {
    binary::write_string(out, name);
    binary::write_varint(out, *version as u64);
}

fn read_view(input: &mut Input) -> Result<ViewName> {
    Ok((input.string()?.to_string(), input.unsigned()?))
}

impl Record {
    /// The body of the record in the journal.
    pub fn write(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match self {
            Record::Apply(texts) => {
                out.push(1);
                binary::write_varint(&mut out, texts.len() as u64);
                for text in texts {
                    binary::write_string(&mut out, text);
                }
            }
            Record::Ingest {
                source,
                batch,
                watermark,
            } => {
                out.push(2);
                binary::write_string(&mut out, source);
                binary::write_string(&mut out, &batch.name);
                binary::write_varint(&mut out, batch.file.rows as u64);
                binary::write_varint(&mut out, batch.late as u64);
                binary::write_zigzag(&mut out, *watermark);
                binary::write_string(&mut out, &batch.file.name);
                binary::write_varint(&mut out, batch.file.bytes as u64);
            }
            Record::Compute {
                view,
                boundary: place,
                parts,
            }
            | Record::Backfill {
                view,
                first: place,
                parts,
            } => {
                out.push(match self {
                    Record::Compute { .. } => 3,
                    _ => 4,
                });
                write_view(&mut out, view);
                binary::write_varint(&mut out, *place as u64);
                write_parts(&mut out, parts);
            }
            Record::Compact { view, parts } => {
                out.push(5);
                write_view(&mut out, view);
                write_parts(&mut out, parts);
            }
            Record::Materialize {
                view,
                boundary,
                file,
            } => {
                out.push(6);
                write_view(&mut out, view);
                binary::write_varint(&mut out, *boundary as u64);
                write_file(&mut out, file);
            }
            Record::Serve { service, file } => {
                out.push(7);
                binary::write_string(&mut out, service);
                write_file(&mut out, file);
            }
        }
        out
    }

    fn read(kind: u8, input: &mut Input) -> Result<Record> {
        let record = match kind {
            1 => Record::Apply(read_list(input, |input| Ok(input.string()?.to_string()))?),
            2 => {
                let source = input.string()?.to_string();
                let name = input.string()?.to_string();
                let rows = input.count()?;
                let late = input.count()?;
                let watermark = input.zigzag()?;
                let file = StoredFile {
                    name: input.string()?.to_string(),
                    rows,
                    bytes: input.count()?,
                };
                Record::Ingest {
                    source,
                    batch: Batch { name, late, file },
                    watermark,
                }
            }
            3 => Record::Compute {
                view: read_view(input)?,
                boundary: input.unsigned()?,
                parts: read_parts(input)?,
            },
            4 => Record::Backfill {
                view: read_view(input)?,
                first: input.unsigned()?,
                parts: read_parts(input)?,
            },
            5 => Record::Compact {
                view: read_view(input)?,
                parts: read_parts(input)?,
            },
            6 => Record::Materialize {
                view: read_view(input)?,
                boundary: input.unsigned()?,
                file: read_file(input)?,
            },
            7 => Record::Serve {
                service: input.string()?.to_string(),
                file: read_file(input)?,
            },
            _ => return Err(Error::Corrupt),
        };
        input.finish()?;
        Ok(record)
    }
}

impl State {
    /// Takes the body of the next record of a journal.
    pub fn replay(&mut self, body: &[u8], is_first: bool) -> Result<()> {
        let mut input = Input::new(body);
        match input.byte()? {
            CHECKPOINT if is_first => *self = State::read_checkpoint(&mut input)?,
            kind => {
                self.apply(Record::read(kind, &mut input)?)?;
            }
        }
        Ok(())
    }

    /// Takes a record, and gives the files that it made useless, by their paths
    /// in the store.
    pub fn apply(&mut self, record: Record) -> Result<Vec<String>> {
        let mut useless = Vec::new();
        match record {
            Record::Apply(texts) => {
                for text in texts {
                    self.define(&text)?;
                }
            }
            Record::Ingest {
                source,
                batch,
                watermark,
            } => {
                let source = self.registry.find_source(&source).ok_or(Error::Corrupt)?;
                self.sources[source].batches.push(batch);
                self.sources[source].watermark = watermark;
            }
            Record::Compute {
                view,
                boundary,
                parts,
            } => {
                let place = self.view_place(&view)?;
                let state = &mut self.views[place];
                state.boundary = boundary;
                for (partition, file) in parts {
                    state.parts.entry(partition).or_default().push(file);
                }
            }
            Record::Backfill { view, first, parts } => {
                let place = self.view_place(&view)?;
                let source = self.registry.views[place].source;
                let state = &mut self.views[place];
                state.epoch += 1;
                state.absorbed = self.sources[source].batches.len();
                for (_, files) in state.parts.split_off(&first) {
                    useless.extend(files.iter().map(|file| offline_path(&view, file)));
                }
                for (partition, file) in parts {
                    state.parts.entry(partition).or_default().push(file);
                }
            }
            Record::Compact { view, parts } => {
                let place = self.view_place(&view)?;
                let state = &mut self.views[place];
                for (partition, file) in parts {
                    let old = state.parts.insert(partition, vec![file]);
                    let old = old.unwrap_or_default();
                    useless.extend(old.iter().map(|file| offline_path(&view, file)));
                }
            }
            Record::Materialize {
                view,
                boundary,
                file,
            } => {
                let place = self.view_place(&view)?;
                let state = &mut self.views[place];
                let epoch = state.epoch;
                let old = state.online.replace(OnlineFile {
                    boundary,
                    epoch,
                    file,
                });
                useless.extend(old.iter().map(|old| online_path(&old.file)));
            }
            Record::Serve { service, file } => {
                let service = self.registry.find_service(&service).ok_or(Error::Corrupt)?;
                self.services[service].push(file);
            }
        }
        self.records += 1;
        Ok(useless)
    }

    fn view_place(&self, (name, version): &ViewName) -> Result<usize> {
        self.registry
            .find_view(name, Some(*version))
            .ok_or(Error::Corrupt)
    }

    /// Adds a definition from its canonical text.
    fn define(&mut self, text: &str) -> Result<()> {
        let definitions = parser::parse_file(text).map_err(|_| Error::Corrupt)?;
        let [definition] = <[_; 1]>::try_from(definitions).map_err(|_| Error::Corrupt)?;
        self.registry
            .define(definition)
            .map_err(|_| Error::Corrupt)?;
        self.sources
            .resize_with(self.registry.sources.len(), || SourceState {
                batches: Vec::new(),
                watermark: -1,
            });
        self.views
            .resize_with(self.registry.views.len(), || ViewState {
                boundary: -1,
                epoch: 0,
                absorbed: 0,
                parts: BTreeMap::new(),
                online: None,
            });
        self.services
            .resize_with(self.registry.services.len(), Vec::new);
        Ok(())
    }

    fn definition_texts(&self) -> Vec<&str> {
        let registry = &self.registry;
        let entities = registry.entities.iter().map(|entity| &entity.text);
        let sources = registry.sources.iter().map(|source| &source.text);
        let views = registry.views.iter().map(|view| &view.text);
        let services = registry.services.iter().map(|service| &service.text);
        let texts = entities.chain(sources).chain(views).chain(services);
        texts.map(String::as_str).collect()
    }

    /// The body of a record that stands for all records so far.
    pub fn write_checkpoint(&self) -> Vec<u8> {
        let mut out = vec![CHECKPOINT];
        binary::write_varint(&mut out, self.records);
        let texts = self.definition_texts();
        binary::write_varint(&mut out, texts.len() as u64);
        for text in texts {
            binary::write_string(&mut out, text);
        }
        for source in &self.sources {
            binary::write_varint(&mut out, source.batches.len() as u64);
            for batch in &source.batches {
                binary::write_string(&mut out, &batch.name);
                binary::write_varint(&mut out, batch.file.rows as u64);
                binary::write_varint(&mut out, batch.late as u64);
                binary::write_string(&mut out, &batch.file.name);
                binary::write_varint(&mut out, batch.file.bytes as u64);
            }
            binary::write_zigzag(&mut out, source.watermark);
        }
        for view in &self.views {
            binary::write_zigzag(&mut out, view.boundary);
            binary::write_varint(&mut out, view.epoch);
            binary::write_varint(&mut out, view.absorbed as u64);
            binary::write_varint(&mut out, view.files() as u64);
            for (&partition, files) in &view.parts {
                for file in files {
                    write_part(&mut out, partition, file);
                }
            }
            match &view.online {
                Some(online) => {
                    out.push(1);
                    binary::write_zigzag(&mut out, online.boundary);
                    binary::write_varint(&mut out, online.epoch);
                    write_file(&mut out, &online.file);
                }
                None => out.push(0),
            }
        }
        for served in &self.services {
            binary::write_varint(&mut out, served.len() as u64);
            for file in served {
                write_file(&mut out, file);
            }
        }
        out
    }

    fn read_checkpoint(input: &mut Input) -> Result<State> {
        let mut state = State {
            records: input.varint()?,
            ..State::default()
        };
        for text in read_list(input, Input::string)? {
            state.define(text)?;
        }
        for source in &mut state.sources {
            source.batches = read_list(input, |input| {
                let name = input.string()?.to_string();
                let rows = input.count()?;
                let late = input.count()?;
                let file = StoredFile {
                    name: input.string()?.to_string(),
                    rows,
                    bytes: input.count()?,
                };
                Ok(Batch { name, late, file })
            })?;
            source.watermark = input.zigzag()?;
        }
        for view in &mut state.views {
            view.boundary = input.zigzag()?;
            view.epoch = input.varint()?;
            view.absorbed = input.count()?;
            for (partition, file) in read_parts(input)? {
                view.parts.entry(partition).or_default().push(file);
            }
            view.online = match input.byte()? {
                0 => None,
                1 => Some(OnlineFile {
                    boundary: input.zigzag()?,
                    epoch: input.varint()?,
                    file: read_file(input)?,
                }),
                _ => return Err(Error::Corrupt),
            };
        }
        for served in &mut state.services {
            *served = read_list(input, read_file)?;
        }
        input.finish()?;
        Ok(state)
    }

    /// The paths of all files that the journal names, by source, view and service.
    pub fn files(&self) -> Vec<(String, &StoredFile)> {
        let mut files = Vec::new();
        for source in &self.sources {
            let stored = source.batches.iter().map(|batch| &batch.file);
            let stored = stored.filter(|file| !file.name.is_empty());
            files.extend(stored.map(|file| (event_path(file), file)));
        }
        for (view, state) in self.registry.views.iter().zip(&self.views) {
            let name = (view.name.clone(), view.version);
            let parts = state.parts.values().flatten();
            files.extend(parts.map(|file| (offline_path(&name, file), file)));
            let online = state.online.iter();
            files.extend(online.map(|online| (online_path(&online.file), &online.file)));
        }
        for served in &self.services {
            files.extend(served.iter().map(|file| (served_path(file), file)));
        }
        files
    }
}

pub fn event_path(file: &StoredFile) -> String {
    format!("events/{}", file.name)
}

pub fn offline_path((view, version): &ViewName, file: &StoredFile) -> String {
    format!("offline/{view}@{version}/{}", file.name)
}

pub fn online_path(file: &StoredFile) -> String {
    format!("online/{}", file.name)
}

pub fn served_path(file: &StoredFile) -> String {
    format!("served/{}", file.name)
}

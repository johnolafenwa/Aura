//! Runs the commands of a script.

use crate::binary::crc32;
use crate::column::{number_of, Column};
use crate::command::{self, Command, Described, Key, ViewRef};
use crate::csv;
use crate::error::{Error, Result};
use crate::registry::Change;
use crate::state::{Record, State};
use crate::store::{self, file_path, Opened, Store};
use crate::{drift, ingestion, lineage, listing, offline, online, parser, serving, training};
use std::fs;
use std::path::{Path, PathBuf};

pub struct Session {
    directory: PathBuf,
    root: PathBuf,
    /// The store, or the error that it could not be opened with.
    store: Result<Store>,
}

fn write_lines(out: &mut Vec<u8>, lines: impl IntoIterator<Item = String>) {
    for line in lines {
        write_line(out, &line);
    }
}

fn write_line(out: &mut Vec<u8>, line: &str) {
    out.extend_from_slice(line.as_bytes());
    out.push(b'\n');
}

fn find_view(state: &State, view: &ViewRef) -> Result<usize> {
    let place = state.registry.find_view(&view.name, view.version);
    place.ok_or(Error::Unknown)
}

/// Finds a view and checks that the key is one of its entity.
fn find_keyed_view(state: &State, view: &ViewRef, key: &Key) -> Result<usize> {
    let place = find_view(state, view)?;
    if state.registry.views[place].entity_kind != key.kind {
        return Err(Error::Type);
    }
    Ok(place)
}

impl Session {
    pub fn open(directory: &Path) -> Self {
        let root = directory.join("store");
        Session {
            directory: directory.to_path_buf(),
            store: Store::open(&root).map(|(store, _)| store),
            root,
        }
    }

    /// The state of the store, when it is open.
    pub fn state(&self) -> Option<&State> {
        self.store.as_ref().ok().map(|store| &store.state)
    }

    /// Runs one line of a script and adds what it prints.
    pub fn run_line(&mut self, line: &str, out: &mut Vec<u8>) {
        let line = line.trim_matches([' ', '\t', '\r']);
        if line.is_empty() || line.starts_with('#') {
            return;
        }
        write_line(out, &format!("> {line}"));
        let start = out.len();
        if let Err(error) = command::parse(line).and_then(|command| self.run(command, out)) {
            out.truncate(start);
            write_line(out, &format!("error: {error}"));
        }
    }

    fn run(&mut self, command: Command, out: &mut Vec<u8>) -> Result<()> {
        match command {
            Command::Print { file } => {
                let text = fs::read_to_string(file_path(&self.directory, &file))?;
                out.extend_from_slice(text.as_bytes());
                if !text.ends_with('\n') {
                    out.push(b'\n');
                }
            }
            Command::Cut { file, size } => {
                let path = file_path(&self.directory, &file);
                let mut bytes = fs::read(&path)?;
                bytes.truncate(bytes.len().saturating_sub(size));
                self.write_changed(&path, &bytes)?;
                write_line(out, &format!("bytes={}", bytes.len()));
            }
            Command::Flip { file, place } => {
                let path = file_path(&self.directory, &file);
                let mut bytes = fs::read(&path)?;
                let byte = bytes.get_mut(place).ok_or(Error::Usage)?;
                *byte = !*byte;
                self.write_changed(&path, &bytes)?;
                write_line(out, "flipped");
            }
            Command::Files => {
                let mut files = Vec::new();
                store::list_files(&self.root, "", &mut files)?;
                files.sort_unstable();
                for path in files {
                    let bytes = fs::read(self.root.join(&path))?;
                    write_line(
                        out,
                        &format!("{path} {} {:08x}", bytes.len(), crc32(&bytes)),
                    );
                }
            }
            Command::Reopen => {
                let opened = self.reopen()?;
                let Opened {
                    records,
                    dropped,
                    removed,
                } = opened;
                write_line(
                    out,
                    &format!("records={records} dropped={dropped} removed={removed}"),
                );
            }
            command => {
                let store = self.store.as_mut().map_err(|error| error.clone())?;
                run_on_store(store, &self.directory, command, out)?;
            }
        }
        Ok(())
    }

    /// Writes a file that `cut` or `flip` changed. It may be one of the store.
    fn write_changed(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        if let Ok(store) = &self.store {
            store.forget();
        }
        Ok(fs::write(path, bytes)?)
    }

    fn reopen(&mut self) -> Result<Opened> {
        match Store::open(&self.root) {
            Ok((store, opened)) => {
                self.store = Ok(store);
                Ok(opened)
            }
            Err(error) => {
                self.store = Err(error.clone());
                Err(error)
            }
        }
    }
}

/// Writes rows of a view as CSV.
fn write_rows(out: &mut Vec<u8>, state: &State, view: usize, columns: &[Column]) {
    let schema = state.registry.views[view].schema();
    csv::write_header(out, schema.iter().map(|(name, _)| name));
    let columns: Vec<&Column> = columns.iter().collect();
    for row in 0..columns[0].len() {
        csv::write_row(out, &columns, row);
        csv::end_row(out);
    }
}

/// Runs a command that needs an open store.
fn run_on_store(
    store: &mut Store,
    directory: &Path,
    command: Command,
    out: &mut Vec<u8>,
) -> Result<()> {
    match command {
        Command::Apply { file } => write_lines(out, apply(store, &file_path(directory, &file))?),
        Command::Ingest { source, file } => {
            let counts = ingestion::ingest(store, directory, &source, &file)?;
            write_line(out, &counts.line());
        }
        Command::Compute { view, to } => {
            let view = find_view(&store.state, &view)?;
            write_line(out, &offline::compute(store, view, to)?.line());
        }
        Command::Backfill { view, from } => {
            let view = find_view(&store.state, &view)?;
            write_line(out, &offline::backfill(store, view, from)?.line());
        }
        Command::Compact { view } => {
            let view = find_view(&store.state, &view)?;
            write_line(out, &offline::compact(store, view)?.line());
        }
        Command::Materialize { view } => {
            let view = find_view(&store.state, &view)?;
            write_line(out, &online::materialize(store, view)?.line());
        }
        Command::Training {
            service,
            requests,
            name,
        } => {
            let trained = training::train(store, directory, &service, &requests, &name)?;
            write_line(out, &trained.line());
        }
        Command::Serve {
            service,
            requests,
            answers,
            batch,
        } => {
            let served = serving::serve(store, directory, &service, &requests, &answers, batch)?;
            write_line(out, &served.line());
        }
        Command::Drift { service, name } => {
            write_lines(out, drift::drift(store, directory, &service, &name)?);
        }
        Command::Show { view, key } => {
            let view = find_keyed_view(&store.state, &view, &key)?;
            let rows = offline::entity_rows(store, view, number_of(&key.value))?;
            write_rows(out, &store.state, view, &rows);
        }
        Command::Online { view, key } => {
            let view = find_keyed_view(&store.state, &view, &key)?;
            match online::find(store, view, number_of(&key.value))? {
                Some(row) => write_rows(out, &store.state, view, &row),
                None => write_line(out, "absent"),
            }
        }
        Command::Lineage { first, second } => {
            let registry = &store.state.registry;
            let lines = lineage::lineage(registry, &first.name, first.version, &second)?;
            write_lines(out, lines);
        }
        Command::Describe(what) => write_line(out, describe(&store.state, &what)?),
        Command::List => write_lines(out, listing::list(&store.state)),
        Command::Checkpoint => write_line(out, &format!("bytes={}", store.checkpoint()?)),
        Command::Check => write_lines(out, check(store)),
        Command::Reopen
        | Command::Files
        | Command::Print { .. }
        | Command::Cut { .. }
        | Command::Flip { .. } => unreachable!("run without a store"),
    }
    Ok(())
}

/// Checks the definitions of a file against a copy of the registry, and keeps them
/// when all are right.
fn apply(store: &mut Store, path: &Path) -> Result<Vec<String>> {
    let text = fs::read_to_string(path)?;
    let mut registry = store.state.registry.clone();
    let mut lines = Vec::new();
    let mut texts = Vec::new();
    for definition in parser::parse_file(&text)? {
        let defined = registry.define(definition)?;
        lines.push(format!("{} {}", defined.label, defined.change.word()));
        if defined.change != Change::Unchanged {
            texts.push(defined.text);
        }
    }
    if !texts.is_empty() {
        store.commit(Record::Apply(texts))?;
    }
    Ok(lines)
}

fn describe<'a>(state: &'a State, what: &Described) -> Result<&'a str> {
    let registry = &state.registry;
    let text = match what {
        Described::Entity(name) => registry
            .find_entity(name)
            .map(|place| &registry.entities[place].text),
        Described::Source(name) => registry
            .find_source(name)
            .map(|place| &registry.sources[place].text),
        Described::View(view) => registry
            .find_view(&view.name, view.version)
            .map(|place| &registry.views[place].text),
        Described::Service(name) => registry
            .find_service(name)
            .map(|place| &registry.services[place].text),
    };
    text.map(String::as_str).ok_or(Error::Unknown)
}

fn check(store: &Store) -> Vec<String> {
    let files = store.state.files();
    let damaged: Vec<String> = files
        .iter()
        .filter(|(path, file)| !store.is_intact(path, file))
        .map(|(path, _)| format!("damaged {path}"))
        .collect();
    let bytes: usize = files.iter().map(|(_, file)| file.bytes).sum();
    let mut lines = vec![format!(
        "files={} bytes={bytes} damaged={}",
        files.len(),
        damaged.len()
    )];
    lines.extend(damaged);
    lines
}

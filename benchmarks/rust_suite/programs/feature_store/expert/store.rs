//! The directory of the store: its journal and its files.

use crate::binary::{self, Input};
use crate::colfile::{self, ColumnFile, Rows};
use crate::column::{Column, Schema};
use crate::error::{Error, Result};
use crate::events::SourceEvents;
use crate::keys::KeySet;
use crate::state::{self, Record, State, StoredFile, ViewName};
use std::cell::RefCell;
use std::collections::HashSet;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

const JOURNAL_START: &[u8] = b"FSJOURN1";

pub struct Store {
    root: PathBuf,
    pub state: State,
    /// The keys that each source has stored, once they were needed.
    pub keys: Vec<Option<KeySet>>,
    /// The events of each source that are in memory.
    pub events: RefCell<Vec<SourceEvents>>,
}

/// What opening a store found.
pub struct Opened {
    pub records: usize,
    /// The bytes that were cut off the end of the journal.
    pub dropped: usize,
    /// The files that the journal does not name.
    pub removed: usize,
}

fn frame(body: &[u8]) -> Vec<u8> {
    let mut record = Vec::with_capacity(body.len() + 8);
    record.extend_from_slice(&(body.len() as u32).to_le_bytes());
    record.extend_from_slice(&binary::crc32(body).to_le_bytes());
    record.extend_from_slice(body);
    record
}

/// The body of the next record, or an error when the journal ends before it does.
fn next_body<'a>(input: &mut Input<'a>) -> Result<&'a [u8]> {
    let (size, crc) = (input.u32()?, input.u32()?);
    let body = input.take(size as usize)?;
    if body.is_empty() || binary::crc32(body) != crc {
        return Err(Error::Corrupt);
    }
    Ok(body)
}

/// The path of a file whose name is relative to a directory, also when it starts
/// with a `/`.
pub fn file_path(directory: &Path, file: &str) -> PathBuf {
    let mut path = directory.as_os_str().to_owned();
    path.push("/");
    path.push(file);
    path.into()
}

/// Adds the files below a directory, by their paths in the store.
pub fn list_files(root: &Path, directory: &str, files: &mut Vec<String>) -> Result<()> {
    for entry in fs::read_dir(root.join(directory))? {
        let entry = entry?;
        let name = entry.file_name().into_string().map_err(|_| Error::Io)?;
        let path = match directory {
            "" => name,
            _ => format!("{directory}/{name}"),
        };
        if entry.file_type()?.is_dir() {
            list_files(root, &path, files)?;
        } else {
            files.push(path);
        }
    }
    Ok(())
}

impl Store {
    pub fn open(root: &Path) -> Result<(Store, Opened)> {
        for directory in ["events", "offline", "online", "served"] {
            fs::create_dir_all(root.join(directory))?;
        }
        let path = root.join("journal");
        let journal = match fs::read(&path) {
            Ok(journal) => journal,
            Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
            Err(_) => return Err(Error::Io),
        };
        let mut state = State::default();
        let mut records = 0;
        let dropped;
        if let Some(rest) = journal.strip_prefix(JOURNAL_START) {
            let mut good = JOURNAL_START.len();
            let mut input = Input::new(rest);
            while let Ok(body) = next_body(&mut input) {
                state.replay(body, records == 0)?;
                records += 1;
                good += 8 + body.len();
            }
            dropped = journal.len() - good;
            if dropped > 0 {
                let file = fs::OpenOptions::new().write(true).open(&path)?;
                file.set_len(good as u64)?;
            }
        } else if JOURNAL_START.starts_with(&journal) {
            dropped = journal.len();
            fs::write(&path, JOURNAL_START)?;
        } else {
            return Err(Error::Corrupt);
        }

        let removed = remove_unnamed(root, &state)?;
        let store = Store {
            root: root.to_path_buf(),
            keys: Vec::new(),
            events: RefCell::default(),
            state,
        };
        let opened = Opened {
            records,
            dropped,
            removed,
        };
        Ok((store, opened))
    }

    /// The name of a new file of the next record.
    pub fn file_name(&self, prefix: &str) -> String {
        format!("{prefix}-{:06}.col", self.state.records + 1)
    }

    /// Writes some rows of a table to a file and gives its size.
    pub fn write_table(
        &self,
        path: &str,
        schema: &Schema,
        columns: &[&Column],
        rows: Rows,
    ) -> Result<usize> {
        let bytes = colfile::write_table(schema, columns, rows);
        let path = self.root.join(path);
        if fs::write(&path, &bytes).is_err() {
            // The directory may not be there yet.
            if let Some(directory) = path.parent() {
                fs::create_dir_all(directory)?;
            }
            fs::write(path, &bytes)?;
        }
        Ok(bytes.len())
    }

    pub fn open_table(&self, path: &str) -> Result<ColumnFile> {
        ColumnFile::open(&self.root.join(path))
    }

    pub fn open_part(&self, view: &ViewName, file: &StoredFile) -> Result<ColumnFile> {
        self.open_table(&state::offline_path(view, file))
    }

    /// Appends a record to the journal, takes it into the state, and removes the
    /// files that it made useless.
    pub fn commit(&mut self, record: Record) -> Result<()> {
        let bytes = frame(&record.write());
        fs::OpenOptions::new()
            .append(true)
            .open(self.root.join("journal"))?
            .write_all(&bytes)?;
        for path in self.state.apply(record)? {
            match fs::remove_file(self.root.join(path)) {
                Err(error) if error.kind() != ErrorKind::NotFound => return Err(Error::Io),
                _ => {}
            }
        }
        Ok(())
    }

    /// Writes a new journal with one record, and gives its size.
    pub fn checkpoint(&mut self) -> Result<usize> {
        let mut journal = JOURNAL_START.to_vec();
        journal.extend(frame(&self.state.write_checkpoint()));
        let path = self.root.join("journal.tmp");
        fs::write(&path, &journal)?;
        fs::rename(path, self.root.join("journal"))?;
        Ok(journal.len())
    }

    /// Writes a file that a command names. When it is one of the store, what is in memory
    /// may be wrong from then on.
    pub fn write_named(&self, directory: &Path, file: &str, bytes: &[u8]) -> Result<()> {
        let path = file_path(directory, file);
        fs::write(&path, bytes)?;
        let (path, root) = (fs::canonicalize(path)?, fs::canonicalize(&self.root)?);
        if path.starts_with(root) {
            self.forget();
        }
        Ok(())
    }

    /// Lets go of the events in memory, so that they are read again.
    pub fn forget(&self) {
        self.events.borrow_mut().clear();
    }

    /// Tells if a file can be read and is as the journal says.
    pub fn is_intact(&self, path: &str, file: &StoredFile) -> bool {
        self.open_table(path).is_ok_and(|table| {
            table.size() == file.bytes && table.rows() == file.rows && table.check().is_ok()
        })
    }
}

fn remove_unnamed(root: &Path, state: &State) -> Result<usize> {
    let mut named: HashSet<String> = state.files().into_iter().map(|(path, _)| path).collect();
    named.insert("journal".to_string());
    let mut files = Vec::new();
    list_files(root, "", &mut files)?;
    files.retain(|path| !named.contains(path));
    for path in &files {
        fs::remove_file(root.join(path))?;
    }
    Ok(files.len())
}

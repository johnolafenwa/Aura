//! The collections in a directory, with their snapshot and log.

use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use crate::error::{Fault, Result};
use crate::journal::Journal;
use crate::operation::{Collections, Operation};
use crate::snapshot;

pub const SNAPSHOT: &str = "snapshot.vdb";
pub const SNAPSHOT_DRAFT: &str = "snapshot.tmp";
pub const LOG: &str = "wal.log";

pub struct Store {
    dir: PathBuf,
    epoch: u32,
    pub collections: Collections,
    journal: Journal,
}

/// What opening found in the log.
#[derive(Clone, Copy, Debug)]
pub struct Recovery {
    pub records: usize,
    pub dropped: usize,
}

impl Store {
    pub fn open(dir: &Path) -> Result<(Store, Recovery)> {
        remove_if_there(&dir.join(SNAPSHOT_DRAFT))?;
        let (epoch, mut collections) = match fs::read(dir.join(SNAPSHOT)) {
            Ok(data) => snapshot::decode(&data)?,
            Err(error) if error.kind() == ErrorKind::NotFound => (0, Collections::new()),
            Err(error) => return Err(error.into()),
        };
        let opened = Journal::open(&dir.join(LOG), epoch, |body| {
            let (name, operation) = Operation::decode(body, &collections)?;
            operation.apply(&name, &mut collections)
        })?;
        let recovery = Recovery {
            records: opened.records,
            dropped: opened.dropped,
        };
        let store = Store {
            dir: dir.to_path_buf(),
            epoch,
            collections,
            journal: opened.journal,
        };
        Ok((store, recovery))
    }

    /// Logs a change and then makes it.
    pub fn commit(&mut self, name: &str, operation: Operation) -> Result<()> {
        self.journal.append(&operation.encode(name))?;
        operation.apply(name, &mut self.collections)
    }

    /// Writes everything to a new snapshot and empties the log. Gives the size
    /// of the snapshot.
    pub fn checkpoint(&mut self) -> Result<usize> {
        for collection in self.collections.values_mut() {
            if 4 * collection.dead() > collection.points.len() {
                collection.compact();
            }
        }
        let epoch = self.epoch.checked_add(1).ok_or(Fault::Range)?;
        let data = snapshot::encode(epoch, &self.collections)?;
        let draft = self.dir.join(SNAPSHOT_DRAFT);
        let mut file = File::create(&draft)?;
        file.write_all(&data)?;
        file.sync_all()?;
        fs::rename(&draft, self.dir.join(SNAPSHOT))?;
        self.epoch = epoch;
        self.journal.restart(epoch)?;
        Ok(data.len())
    }
}

pub fn remove_if_there(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

//! The files that the tools work on.

use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

/// An error of a tool.
#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub kind: String,
    pub detail: String,
}

impl Failure {
    pub fn new(kind: &str, detail: impl Into<String>) -> Failure {
        Failure {
            kind: kind.to_string(),
            detail: detail.into(),
        }
    }
}

/// Why something could not be done: an error that the script sees, or one that ends the program.
#[derive(Debug)]
pub enum Fault {
    Failed(Failure),
    Io(io::Error),
}

impl From<io::Error> for Fault {
    fn from(error: io::Error) -> Fault {
        Fault::Io(error)
    }
}

impl From<Failure> for Fault {
    fn from(failure: Failure) -> Fault {
        Fault::Failed(failure)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Replace,
    Append,
    Create,
}

pub struct Workspace {
    root: PathBuf,
}

/// What has a path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Entry {
    Nothing,
    File,
    Folder,
}

impl Workspace {
    pub fn new(root: PathBuf) -> Workspace {
        Workspace { root }
    }

    /// The entry at a normalized path.
    pub fn entry(&self, path: &str) -> io::Result<Entry> {
        match fs::metadata(self.root.join(path)) {
            Ok(data) if data.is_dir() => Ok(Entry::Folder),
            Ok(_) => Ok(Entry::File),
            Err(error) if is_missing(&error) => Ok(Entry::Nothing),
            Err(error) => Err(error),
        }
    }

    /// The bytes of a file, or nothing when there is no file.
    pub fn bytes(&self, path: &str) -> io::Result<Option<Vec<u8>>> {
        match fs::read(self.root.join(path)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if is_missing(&error) => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn text(&self, path: &str) -> Result<String, Fault> {
        let bytes = self
            .bytes(path)?
            .ok_or_else(|| Failure::new("not_found", path))?;
        String::from_utf8(bytes).map_err(|_| Failure::new("not_text", path).into())
    }

    /// Whether a file can be made at the path: no folder has it and no file is in its way.
    pub fn has_room(&self, path: &str) -> io::Result<bool> {
        if self.entry(path)? == Entry::Folder {
            return Ok(false);
        }
        for (end, _) in path.rmatch_indices('/') {
            match self.entry(&path[..end])? {
                Entry::Folder => return Ok(true),
                Entry::File => return Ok(false),
                Entry::Nothing => {}
            }
        }
        Ok(true)
    }

    pub fn write(&self, path: &str, text: &str, mode: Mode) -> Result<(), Fault> {
        if mode == Mode::Create && self.entry(path)? != Entry::Nothing {
            return Err(Failure::new("exists", path).into());
        }
        if !self.has_room(path)? {
            return Err(Failure::new("not_a_file", path).into());
        }
        let full = self.root.join(path);
        if let Some(folder) = full.parent() {
            fs::create_dir_all(folder)?;
        }
        let mut options = fs::OpenOptions::new();
        if mode == Mode::Append {
            options.append(true);
        } else {
            options.write(true).truncate(true);
        }
        options
            .create(true)
            .open(full)?
            .write_all(text.as_bytes())?;
        Ok(())
    }

    pub fn remove(&self, path: &str) -> Result<(), Fault> {
        if self.entry(path)? != Entry::File {
            return Err(Failure::new("not_found", path).into());
        }
        fs::remove_file(self.root.join(path))?;
        Ok(())
    }

    /// The paths of all files at or below a path, in order.
    pub fn files(&self, path: &str) -> Result<Vec<String>, Fault> {
        let mut found = Vec::new();
        match self.entry(path)? {
            Entry::Nothing => return Err(Failure::new("not_found", path).into()),
            Entry::File => found.push(path.to_string()),
            Entry::Folder => {
                let start = if path == "." { "" } else { path };
                collect(&self.root.join(path), start, &mut found)?;
                found.sort_unstable();
            }
        }
        Ok(found)
    }
}

fn collect(folder: &Path, path: &str, found: &mut Vec<String>) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_str().ok_or(ErrorKind::InvalidData)?;
        let path = if path.is_empty() {
            name.to_string()
        } else {
            format!("{path}/{name}")
        };
        if entry.file_type()?.is_dir() {
            collect(&entry.path(), &path, found)?;
        } else {
            found.push(path);
        }
    }
    Ok(())
}

fn is_missing(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::NotFound
            | ErrorKind::NotADirectory
            | ErrorKind::IsADirectory
            | ErrorKind::InvalidFilename
    )
}

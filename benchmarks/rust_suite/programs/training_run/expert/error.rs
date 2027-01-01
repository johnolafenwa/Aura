//! The errors that the program prints, and the file access that makes most of them.

use std::fmt;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A code of the specification, with its detail if it has one.
    Fault(&'static str, Option<String>),
    /// A step or a sample whose numbers are not finite.
    Diverged(Option<usize>),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn plain(code: &'static str) -> Self {
        Error::Fault(code, None)
    }

    pub fn new(code: &'static str, detail: impl Into<String>) -> Self {
        Error::Fault(code, Some(detail.into()))
    }

    pub fn usage() -> Self {
        Error::plain("usage")
    }

    /// A file that cannot be read or written. Only the last part of its path is told.
    pub fn io(path: &Path) -> Self {
        let text = path.to_string_lossy();
        let name = text.rsplit('/').next().filter(|name| !name.is_empty());
        Error::Fault("io", name.map(String::from))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Fault(code, None) => write!(f, "error: {code}"),
            Error::Fault(code, Some(detail)) => write!(f, "error: {code}: {detail}"),
            Error::Diverged(None) => write!(f, "error: diverged"),
            Error::Diverged(Some(step)) => write!(f, "error: diverged: step {step}"),
        }
    }
}

impl std::error::Error for Error {}

pub fn read(path: &Path) -> Result<Vec<u8>> {
    fs::read(path).map_err(|_| Error::io(path))
}

pub fn read_text(path: &Path) -> Result<String> {
    String::from_utf8(read(path)?).map_err(|_| Error::io(path))
}

pub fn write(path: &Path, data: &[u8]) -> Result<()> {
    fs::write(path, data).map_err(|_| Error::io(path))
}

/// The names in a directory, sorted by their bytes.
pub fn list(path: &Path) -> Result<Vec<String>> {
    let entries = fs::read_dir(path).map_err(|_| Error::io(path))?;
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|_| Error::io(path))?;
        names.push(entry.file_name().to_string_lossy().into_owned());
    }
    names.sort();
    Ok(names)
}

/// Removes a file, or a directory with all in it.
pub fn remove(path: &Path) -> Result<()> {
    let is_directory = fs::symlink_metadata(path).is_ok_and(|data| data.is_dir());
    let removed = if is_directory {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    };
    removed.map_err(|_| Error::io(path))
}

/// Copies a directory with all in it to a new one, which must not be inside it.
pub fn copy_directory(from: &Path, to: &Path) -> std::io::Result<()> {
    let known = to.ancestors().find(|path| path.exists());
    if fs::canonicalize(known.unwrap_or(to))?.starts_with(fs::canonicalize(from)?) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let entries: Vec<_> = fs::read_dir(from)?.collect::<std::io::Result<_>>()?;
    fs::create_dir_all(to)?;
    for entry in entries {
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_directory(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

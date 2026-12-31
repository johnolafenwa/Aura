use std::fmt;

/// The error codes a statement can print.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Syntax,
    NoSuchTable,
    NoSuchColumn,
    NoSuchFunction,
    Duplicate,
    Type,
    Overflow,
    Corrupt,
    Io,
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Error::Syntax => "syntax",
            Error::NoSuchTable => "no such table",
            Error::NoSuchColumn => "no such column",
            Error::NoSuchFunction => "no such function",
            Error::Duplicate => "duplicate",
            Error::Type => "type",
            Error::Overflow => "overflow",
            Error::Corrupt => "corrupt",
            Error::Io => "io",
        })
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(_: std::io::Error) -> Self {
        Error::Io
    }
}

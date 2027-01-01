//! The error codes of the specification.

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Syntax,
    NoSuchTable,
    NoSuchColumn,
    AmbiguousColumn,
    NoSuchIndex,
    NoSuchFunction,
    AlreadyExists,
    Columns,
    Type,
    Overflow,
    NotNull,
    Check,
    Unique,
    Aggregate,
    TooLarge,
    Transaction,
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
            Error::AmbiguousColumn => "ambiguous column",
            Error::NoSuchIndex => "no such index",
            Error::NoSuchFunction => "no such function",
            Error::AlreadyExists => "already exists",
            Error::Columns => "columns",
            Error::Type => "type",
            Error::Overflow => "overflow",
            Error::NotNull => "not null",
            Error::Check => "check",
            Error::Unique => "unique",
            Error::Aggregate => "aggregate",
            Error::TooLarge => "too large",
            Error::Transaction => "transaction",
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

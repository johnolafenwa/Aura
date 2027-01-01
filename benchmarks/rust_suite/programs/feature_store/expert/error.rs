//! What can go wrong in a command, with the words that the script prints.

use std::fmt;

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    Io,
    Corrupt,
    Header,
    /// A bad record of a request file, counted from 1.
    Row(usize),
    Usage,
    /// A bad token in a command.
    Token,
    /// A bad token or bad grammar in a file of definitions, with its line.
    Syntax(usize),
    Unknown,
    Duplicate,
    Immutable,
    Window,
    Type,
    Version,
    Empty,
    Open,
    Full,
    /// A definition that fails one of the checks, for example `view spend`.
    Definition(Box<Error>, String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let word = match self {
            Error::Io => "io",
            Error::Corrupt => "corrupt",
            Error::Header => "header",
            Error::Row(number) => return write!(f, "row: {number}"),
            Error::Usage => "usage",
            Error::Token => "syntax",
            Error::Syntax(line) => return write!(f, "syntax: line {line}"),
            Error::Unknown => "unknown",
            Error::Duplicate => "duplicate",
            Error::Immutable => "immutable",
            Error::Window => "window",
            Error::Type => "type",
            Error::Version => "version",
            Error::Empty => "empty",
            Error::Open => "open",
            Error::Full => "full",
            Error::Definition(error, what) => return write!(f, "{error}: {what}"),
        };
        f.write_str(word)
    }
}

impl From<std::io::Error> for Error {
    fn from(_: std::io::Error) -> Self {
        Error::Io
    }
}

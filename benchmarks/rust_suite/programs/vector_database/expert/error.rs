//! The errors that a statement can end with.

use std::fmt;
use std::io;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    Syntax,
    NoSuchCollection,
    NoSuchField,
    NoSuchPoint,
    NoSuchIndex,
    Exists,
    Duplicate,
    DuplicateId,
    Dimension,
    ZeroVector,
    Type,
    Range,
    Corrupt,
    Io,
    Closed,
}

pub type Result<T> = std::result::Result<T, Fault>;

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Fault::Syntax => "syntax",
            Fault::NoSuchCollection => "no such collection",
            Fault::NoSuchField => "no such field",
            Fault::NoSuchPoint => "no such point",
            Fault::NoSuchIndex => "no such index",
            Fault::Exists => "exists",
            Fault::Duplicate => "duplicate",
            Fault::DuplicateId => "duplicate id",
            Fault::Dimension => "dimension",
            Fault::ZeroVector => "zero vector",
            Fault::Type => "type",
            Fault::Range => "range",
            Fault::Corrupt => "corrupt",
            Fault::Io => "io",
            Fault::Closed => "closed",
        })
    }
}

impl std::error::Error for Fault {}

impl From<io::Error> for Fault {
    fn from(_: io::Error) -> Fault {
        Fault::Io
    }
}

/// `Ok` when the condition holds, else the fault.
pub fn ensure(condition: bool, fault: Fault) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(fault)
    }
}

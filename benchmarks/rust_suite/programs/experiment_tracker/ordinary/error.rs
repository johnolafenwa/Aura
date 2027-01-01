//! The errors a statement can have.

use std::fmt;
use std::io;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    Syntax,
    Range,
    Type,
    Io,
    Corrupt,
    Closed,
    Duplicate,
    Conflict,
    State,
    Order,
    Done,
    Empty,
    NoProject,
    NoRun,
    NoSweep,
    NoMetric,
    NoField,
    NoFunction,
    NoArtefact,
}

pub type Result<T> = std::result::Result<T, Fault>;

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Fault::Syntax => "syntax",
            Fault::Range => "range",
            Fault::Type => "type",
            Fault::Io => "io",
            Fault::Corrupt => "corrupt",
            Fault::Closed => "closed",
            Fault::Duplicate => "duplicate",
            Fault::Conflict => "conflict",
            Fault::State => "state",
            Fault::Order => "order",
            Fault::Done => "done",
            Fault::Empty => "empty",
            Fault::NoProject => "no such project",
            Fault::NoRun => "no such run",
            Fault::NoSweep => "no such sweep",
            Fault::NoMetric => "no such metric",
            Fault::NoField => "no such field",
            Fault::NoFunction => "no such function",
            Fault::NoArtefact => "no such artefact",
        })
    }
}

impl From<io::Error> for Fault {
    fn from(_: io::Error) -> Fault {
        Fault::Io
    }
}

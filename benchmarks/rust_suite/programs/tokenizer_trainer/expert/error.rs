//! The reasons a command can fail.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Syntax,
    Option,
    State,
    Io,
    Format,
    Unsupported,
    Corrupt,
    Mismatch,
    Id,
    Task,
}

impl Error {
    pub fn code(self) -> &'static str {
        match self {
            Error::Syntax => "syntax",
            Error::Option => "option",
            Error::State => "state",
            Error::Io => "io",
            Error::Format => "format",
            Error::Unsupported => "unsupported",
            Error::Corrupt => "corrupt",
            Error::Mismatch => "mismatch",
            Error::Id => "id",
            Error::Task => "task",
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(_: std::io::Error) -> Self {
        Error::Io
    }
}

pub type Result<T> = std::result::Result<T, Error>;

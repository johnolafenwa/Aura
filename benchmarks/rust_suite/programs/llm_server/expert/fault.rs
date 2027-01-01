//! What can go wrong with a file, a command or a setting.

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    Usage,
    State,
    Io,
    Header,
    Dtype,
    Layout,
    Config,
    Tensor,
    Tokenizer,
    Vocab,
    Settings,
    Request,
}

pub type Result<T> = std::result::Result<T, Fault>;

impl Fault {
    pub fn code(self) -> &'static str {
        match self {
            Fault::Usage => "usage",
            Fault::State => "state",
            Fault::Io => "io",
            Fault::Header => "header",
            Fault::Dtype => "dtype",
            Fault::Layout => "layout",
            Fault::Config => "config",
            Fault::Tensor => "tensor",
            Fault::Tokenizer => "tokenizer",
            Fault::Vocab => "vocab",
            Fault::Settings => "settings",
            Fault::Request => "request",
        }
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for Fault {}

impl From<std::io::Error> for Fault {
    fn from(_: std::io::Error) -> Self {
        Fault::Io
    }
}

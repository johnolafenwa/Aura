use std::fmt;

/// Why a command failed: a code from the specification and what it is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub code: &'static str,
    pub detail: String,
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "error: {}: {}", self.code, self.detail)
    }
}

impl std::error::Error for Error {}

fn error(code: &'static str, detail: impl Into<String>) -> Error {
    Error {
        code,
        detail: detail.into(),
    }
}

pub fn syntax(detail: impl Into<String>) -> Error {
    error("syntax", detail)
}

pub fn io(file: &str) -> Error {
    error("io", file)
}

pub fn corrupt(file: &str, reason: impl fmt::Display) -> Error {
    error("corrupt", format!("{file}: {reason}"))
}

pub fn unsupported(detail: impl Into<String>) -> Error {
    error("unsupported", detail)
}

pub fn rule(detail: impl Into<String>) -> Error {
    error("rule", detail)
}

pub fn plan(subject: &str, reason: impl fmt::Display) -> Error {
    error("plan", format!("{subject}: {reason}"))
}

pub fn range(tensor: &str, reason: &str) -> Error {
    error("range", format!("{tensor}: {reason}"))
}

pub fn config(key: &str) -> Error {
    error("config", key)
}

pub fn checksum(file: &str) -> Error {
    error("checksum", file)
}

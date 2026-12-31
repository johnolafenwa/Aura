//! Errors with a place in the source.

/// A line and a byte column, both from 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    pub line: usize,
    pub column: usize,
}

#[derive(Debug)]
pub struct Fault {
    pub at: Position,
    pub message: String,
}

pub type Checked<T> = Result<T, Fault>;

/// The error `message` at `at`, as a result of any type.
pub fn fail<T>(at: Position, message: impl Into<String>) -> Checked<T> {
    Err(Fault {
        at,
        message: message.into(),
    })
}

impl Fault {
    /// The message with the line of the source that it is about.
    pub fn render(&self, source: &str) -> String {
        let Position { line, column } = self.at;
        let text = source.split('\n').nth(line - 1).unwrap_or("");
        format!(
            "error at {line}:{column}: {}\n{text}\n{:>column$}\n",
            self.message, "^"
        )
    }
}

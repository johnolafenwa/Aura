//! Runs a script of statements and directives.

use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};

use crate::check;
use crate::database::{Database, Outcome};
use crate::error::Result;

/// Appends what a statement prints.
pub fn print_result(result: &Result<Outcome>, out: &mut String) {
    // Writing to a string never fails.
    let _ = match result {
        Ok(Outcome::Rows(rows)) => {
            for row in rows {
                for (position, value) in row.iter().enumerate() {
                    if position > 0 {
                        out.push('|');
                    }
                    let _ = write!(out, "{value}");
                }
                out.push('\n');
            }
            Ok(())
        }
        Ok(Outcome::Changed(count)) => writeln!(out, "ok {count}"),
        Ok(Outcome::Done) => writeln!(out, "ok"),
        Err(error) => writeln!(out, "error: {error}"),
    };
}

/// Runs a script. `emit` gets the output of one statement or directive at a
/// time. An error is returned only when the database cannot be opened.
pub fn run(text: &str, directory: &Path, mut emit: impl FnMut(&str) -> Result<()>) -> Result<()> {
    let mut session = Session {
        directory: directory.to_path_buf(),
        database: Database::open(directory)?,
        output: String::new(),
    };
    let mut statement = String::new();
    for line in text.lines() {
        if statement.is_empty() {
            if line.trim().is_empty() || line.starts_with("--") {
                continue;
            }
            if line.starts_with('.') {
                session.directive(line)?;
                emit(&session.take_output())?;
                continue;
            }
        } else {
            statement.push('\n');
        }
        statement.push_str(line);
        if line.trim_end().ends_with(';') {
            session.statement(&statement);
            emit(&session.take_output())?;
            statement.clear();
        }
    }
    // The end of the text ends the last statement.
    if !statement.is_empty() {
        session.statement(&statement);
        emit(&session.take_output())?;
    }
    Ok(())
}

struct Session {
    directory: PathBuf,
    database: Database,
    output: String,
}

impl Session {
    fn take_output(&mut self) -> String {
        std::mem::take(&mut self.output)
    }

    fn statement(&mut self, sql: &str) {
        print_result(&self.database.execute(sql), &mut self.output);
    }

    fn directive(&mut self, line: &str) -> Result<()> {
        let mut words = line.split_ascii_whitespace();
        match (
            words.next(),
            words.next().map(str::parse::<u64>),
            words.next(),
        ) {
            (Some(".reopen"), None, None) => self.reopen()?,
            (Some(".cut"), Some(Ok(bytes)), None) => {
                let log = OpenOptions::new()
                    .write(true)
                    .open(self.directory.join("data.wal"))?;
                log.set_len(log.metadata()?.len().saturating_sub(bytes))?;
                self.reopen()?;
            }
            (Some(".stats"), None, None) => {
                let pager = self.database.pager();
                let _ = writeln!(
                    self.output,
                    "pages={} free={} frames={}",
                    pager.page_count(),
                    pager.free_count(),
                    pager.frame_count()
                );
            }
            (Some(".check"), None, None) => {
                self.output.push_str(match check::check(&self.database) {
                    Ok(()) => "ok\n",
                    Err(_) => "error: corrupt\n",
                });
            }
            _ => self.output.push_str("error: syntax\n"),
        }
        Ok(())
    }

    fn reopen(&mut self) -> Result<()> {
        self.database = Database::open(&self.directory)?;
        Ok(())
    }
}

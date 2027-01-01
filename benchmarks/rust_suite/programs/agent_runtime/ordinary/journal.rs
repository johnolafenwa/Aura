//! The log of a run: one record a line, with a checksum.

use crate::json;
use crate::value::{Object, Value};
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

/// The JSON text of a record and its value.
pub struct Record {
    pub text: String,
    pub value: Object,
}

/// The good records of a log and the bytes after them.
pub struct Log {
    pub records: Vec<Record>,
    pub good: usize,
    pub dropped: usize,
}

fn read_record(line: &[u8], number: usize) -> Option<Record> {
    let line = std::str::from_utf8(line).ok()?;
    let (sum, text) = line.split_at_checked(8)?;
    let text = text.strip_prefix(' ')?;
    if sum != format!("{:08x}", crc32fast::hash(text.as_bytes())) {
        return None;
    }
    let Ok(Value::Object(value)) = json::parse(text) else {
        return None;
    };
    if !matches!(value.get("n"), Some(Value::Int(n)) if *n == number as i64) {
        return None;
    }
    Some(Record {
        text: text.to_string(),
        value,
    })
}

impl Log {
    pub fn read(path: &Path) -> io::Result<Log> {
        let bytes = std::fs::read(path)?;
        let mut records = Vec::new();
        let mut good = 0;
        while let Some(length) = bytes[good..].iter().position(|&b| b == b'\n') {
            let Some(record) = read_record(&bytes[good..good + length], records.len()) else {
                break;
            };
            records.push(record);
            good += length + 1;
        }
        Ok(Log {
            records,
            good,
            dropped: bytes.len() - good,
        })
    }
}

pub fn write_line(text: &str, out: &mut Vec<u8>) {
    let sum = crc32fast::hash(text.as_bytes());
    writeln!(out, "{sum:08x} {text}").expect("writing to memory");
}

/// Where the records of a run go: they are compared with old ones while there are any, then added
/// to the file.
pub struct Journal {
    file: Option<File>,
    old: Vec<Record>,
    /// How many records there are.
    pub count: usize,
    /// At this many records the run stops.
    stop: Option<usize>,
}

/// What came of a record.
pub enum Written {
    Added,
    /// The limit is reached.
    Stopped,
    /// It is not the record that the log has here.
    Different,
}

impl Journal {
    pub fn create(path: &Path, stop: Option<usize>) -> io::Result<Journal> {
        Ok(Journal {
            file: Some(File::create(path)?),
            old: Vec::new(),
            count: 0,
            stop,
        })
    }

    /// Goes through the old records, then on in the file, which holds only them.
    pub fn resume(path: &Path, old: Vec<Record>, stop: Option<usize>) -> io::Result<Journal> {
        Ok(Journal {
            file: Some(OpenOptions::new().append(true).open(path)?),
            old,
            count: 0,
            stop,
        })
    }

    /// Goes through the old records and stops there.
    pub fn replay(old: Vec<Record>) -> Journal {
        Journal {
            file: None,
            count: 0,
            stop: Some(old.len()),
            old,
        }
    }

    pub fn is_stopped(&self) -> bool {
        self.stop == Some(self.count)
    }

    /// The record that comes next in the log.
    pub fn next(&self) -> Option<&Object> {
        self.old.get(self.count).map(|record| &record.value)
    }

    pub fn write(&mut self, record: Object) -> io::Result<Written> {
        if self.is_stopped() {
            return Ok(Written::Stopped);
        }
        let text = Value::Object(record).canonical();
        if let Some(old) = self.old.get(self.count) {
            if old.text != text {
                return Ok(Written::Different);
            }
        } else if let Some(file) = &mut self.file {
            let mut line = Vec::new();
            write_line(&text, &mut line);
            file.write_all(&line)?;
        }
        self.count += 1;
        Ok(Written::Added)
    }
}

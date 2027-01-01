//! The log of a run: one record a line, with a checksum.

use crate::json::{self, Scanner};
use crate::value::{write_int, write_text, Value};
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::ops::Range;
use std::path::Path;

/// Why a run goes no further, though it has not ended.
#[derive(Debug)]
pub enum Halt {
    Stopped,
    Diverged,
    Waiting,
    Io(io::Error),
}

impl From<io::Error> for Halt {
    fn from(error: io::Error) -> Halt {
        Halt::Io(error)
    }
}

/// The checksum of a line and the space after it.
const HEAD: usize = 9;

/// The good records of a log.
#[derive(Default)]
pub struct Log {
    text: String,
    records: Vec<Range<usize>>,
    known: Known,
    pub good: usize,
    pub dropped: usize,
}

/// The checksum and the kind of each record that this program wrote to a log. While they are kept
/// the log was not altered, so a line with the same checksum at the same place is that record.
pub type Known = Vec<(u32, &'static str)>;

fn hex(sum: u32) -> [u8; 8] {
    let digits = b"0123456789abcdef";
    std::array::from_fn(|at| digits[(sum >> (28 - 4 * at)) as usize & 15])
}

/// Whether the text after a checksum is JSON with the right number.
fn is_record(text: &str, number: i64) -> bool {
    let mut own = None;
    let scanned = Scanner::new(text).object(|key, start, end| {
        if key == b"n" {
            own = text[start..end].parse().ok();
        }
    });
    if scanned.is_none() {
        own = json::parse(text)
            .ok()
            .and_then(|record| record.as_object()?.get("n")?.as_int());
    }
    own == Some(number)
}

impl Log {
    pub fn read(path: &Path, known: &Known) -> io::Result<Log> {
        let mut bytes = std::fs::read(path)?;
        let length = bytes.len();
        let mut records = Vec::with_capacity(length / 256);
        let mut good = 0;
        for end in memchr::memchr_iter(b'\n', &bytes) {
            let line = &bytes[good..end];
            if line.len() < HEAD || line[HEAD - 1] != b' ' {
                break;
            }
            let (sum, number) = (crc32fast::hash(&line[HEAD..]), records.len());
            if hex(sum) != line[..8] {
                break;
            }
            if known.get(number).is_none_or(|(known, _)| *known != sum) {
                let text = std::str::from_utf8(&line[HEAD..]);
                if !text.is_ok_and(|text| is_record(text, number as i64)) {
                    break;
                }
            }
            records.push(good + HEAD..end);
            good = end + 1;
        }
        bytes.truncate(good);
        Ok(Log {
            text: String::from_utf8(bytes).expect("each line is UTF-8"),
            known: known[..known.len().min(records.len())].to_vec(),
            records,
            good,
            dropped: length - good,
        })
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// The JSON texts of all records, or of those of a kind.
    pub fn of_kind<'a>(&'a self, kind: Option<&'a str>) -> impl Iterator<Item = &'a str> {
        let is_wanted = move |number: usize, text: &str| match (kind, self.known.get(number)) {
            (None, _) => true,
            (Some(kind), Some((_, own))) => kind == *own,
            (Some(kind), None) => {
                let [own] = entries(text, ["e"]);
                own.is_some_and(|own| own.as_text().is_some_and(|own| **own == *kind))
            }
        };
        let texts = self.records.iter().map(|r| &self.text[r.clone()]);
        let texts = texts.enumerate();
        texts
            .filter(move |(number, text)| is_wanted(*number, text))
            .map(|(_, text)| text)
    }

    /// The JSON text of a record.
    pub fn get(&self, number: usize) -> Option<&str> {
        self.records.get(number).map(|r| &self.text[r.clone()])
    }

    /// The log with another text for a record.
    pub fn with(&self, number: usize, text: &str) -> Vec<u8> {
        let range = &self.records[number];
        let mut all = self.text.as_bytes()[..range.start - HEAD].to_vec();
        all.extend_from_slice(&hex(crc32fast::hash(text.as_bytes())));
        all.push(b' ');
        all.extend_from_slice(text.as_bytes());
        all.extend_from_slice(&self.text.as_bytes()[range.end..]);
        all
    }
}

/// The values of some entries of a record. The others are not made.
pub fn entries<const N: usize>(text: &str, wanted: [&str; N]) -> [Option<Value>; N] {
    let mut places = [const { None }; N];
    let scanned = Scanner::new(text).object(|key, start, end| {
        if let Some(at) = wanted.iter().position(|name| name.as_bytes() == key) {
            places[at] = Some(start..end);
        }
    });
    if scanned.is_some() {
        return places.map(|place| {
            let text = &text[place?];
            let value = json::parse(text).ok()?;
            value.keep_canonical(text);
            Some(value)
        });
    }
    let record = json::parse(text).unwrap_or(Value::Null);
    wanted.map(|name| record.as_object()?.get(name).cloned())
}

/// Where the records of a run go: they are compared with old ones while there are any, then added
/// to the file.
pub struct Journal {
    file: Option<File>,
    old: Log,
    /// The lines that the file does not have yet.
    out: Vec<u8>,
    known: Known,
    /// How many records there are.
    pub count: usize,
    /// At this many records the run stops.
    stop: Option<usize>,
}

impl Journal {
    fn new(file: Option<File>, mut old: Log, stop: Option<usize>) -> Journal {
        Journal {
            file,
            known: std::mem::take(&mut old.known),
            old,
            out: Vec::with_capacity(16384),
            count: 0,
            stop,
        }
    }

    pub fn create(path: &Path, stop: Option<usize>) -> io::Result<Journal> {
        let file = File::create(path)?;
        Ok(Journal::new(Some(file), Log::default(), stop))
    }

    /// Goes through the old records, then on in the file, which holds only them.
    pub fn resume(path: &Path, old: Log, stop: Option<usize>) -> io::Result<Journal> {
        let file = OpenOptions::new().append(true).open(path)?;
        Ok(Journal::new(Some(file), old, stop))
    }

    /// Goes through the old records and stops there.
    pub fn replay(old: Log) -> Journal {
        let stop = Some(old.len());
        Journal::new(None, old, stop)
    }

    pub fn check_stop(&self) -> Result<(), Halt> {
        if self.stop == Some(self.count) {
            return Err(Halt::Stopped);
        }
        Ok(())
    }

    /// The record that comes next in the log.
    pub fn next(&self) -> Option<&str> {
        self.old.get(self.count)
    }

    /// Starts a record. Its entries have to come in the order of their names.
    pub fn record(&mut self) -> Result<Record<'_>, Halt> {
        self.check_stop()?;
        let start = self.out.len();
        self.out.extend_from_slice(b"00000000 {");
        Ok(Record {
            journal: self,
            start,
            kind: "",
        })
    }

    /// What is known of the log when the run goes no further.
    pub fn known(self) -> Known {
        self.known
    }

    /// Hands the new records to the operating system.
    pub fn flush(&mut self) -> io::Result<()> {
        if let (Some(file), false) = (&mut self.file, self.out.is_empty()) {
            file.write_all(&self.out)?;
            self.out.clear();
        }
        Ok(())
    }
}

/// A record while it is written.
pub struct Record<'a> {
    journal: &'a mut Journal,
    start: usize,
    kind: &'static str,
}

impl Record<'_> {
    /// The place for the value of an entry.
    pub fn entry(&mut self, name: &str) -> &mut Vec<u8> {
        let out = &mut self.journal.out;
        if out.last() != Some(&b'{') {
            out.push(b',');
        }
        out.push(b'"');
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(b"\":");
        out
    }

    pub fn int(&mut self, name: &str, int: i64) {
        write_int(int, self.entry(name));
    }

    pub fn text(&mut self, name: &str, text: &str) {
        write_text(text, self.entry(name));
    }

    /// A text without anything to escape.
    pub fn word(&mut self, name: &str, word: &str) {
        let out = self.entry(name);
        out.push(b'"');
        out.extend_from_slice(word.as_bytes());
        out.push(b'"');
    }

    pub fn bool(&mut self, name: &str, bool: bool) {
        Value::Bool(bool).write_canonical(self.entry(name));
    }

    /// The entry `e`.
    pub fn kind(&mut self, kind: &'static str) {
        self.kind = kind;
        self.word("e", kind);
    }

    pub fn number(&mut self) {
        let count = self.journal.count as i64;
        self.int("n", count);
    }

    /// Ends the record: the old one has to be equal, or it is new.
    pub fn end(self) -> Result<(), Halt> {
        let Record {
            journal,
            start,
            kind,
        } = self;
        journal.out.push(b'}');
        let own = &journal.out[start + HEAD..];
        if let Some(old) = journal.old.get(journal.count) {
            let is_same = old.as_bytes() == own;
            journal.out.truncate(start);
            if !is_same {
                return Err(Halt::Diverged);
            }
        } else {
            let sum = crc32fast::hash(own);
            // Of a log that was altered nothing is known, also not of its new records.
            if journal.known.len() == journal.count {
                journal.known.push((sum, kind));
            }
            journal.out[start..start + 8].copy_from_slice(&hex(sum));
            journal.out.push(b'\n');
        }
        journal.count += 1;
        Ok(())
    }
}

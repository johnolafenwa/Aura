//! The write-ahead log.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::bytes::{Decoder, Encoder};
use crate::error::{ensure, Fault, Result};

const OPENING: &[u8; 8] = b"VDBWAL01";
const HEADER: usize = 12;

pub struct Journal {
    file: File,
}

/// What a journal held when it was opened.
pub struct Opened {
    pub journal: Journal,
    pub records: usize,
    pub dropped: usize,
}

impl Journal {
    /// Opens the log beside a snapshot of the given epoch, hands each record
    /// to `replay` and cuts off what is not whole.
    pub fn open(
        path: &Path,
        epoch: u32,
        mut replay: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<Opened> {
        let file = OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .open(path)?;
        let mut journal = Journal { file };
        let mut data = Vec::new();
        journal.file.read_to_end(&mut data)?;

        if data.len() >= HEADER {
            let mut header = Decoder::new(&data);
            ensure(header.take(OPENING.len())? == OPENING, Fault::Corrupt)?;
            let logged = header.u32()?;
            ensure(logged <= epoch, Fault::Corrupt)?;
            if logged == epoch {
                let (records, whole) = replay_records(&data, &mut replay)?;
                if whole < data.len() {
                    journal.file.set_len(whole as u64)?;
                }
                return Ok(Opened {
                    journal,
                    records,
                    dropped: data.len() - whole,
                });
            }
        }
        journal.restart(epoch)?;
        Ok(Opened {
            journal,
            records: 0,
            dropped: 0,
        })
    }

    /// Drops all records and begins the given epoch.
    pub fn restart(&mut self, epoch: u32) -> Result<()> {
        let mut header = Encoder::default();
        header.data.extend_from_slice(OPENING);
        header.u32(epoch);
        self.file.set_len(0)?;
        self.file.write_all(&header.data)?;
        Ok(())
    }

    pub fn append(&mut self, body: &[u8]) -> Result<()> {
        let mut record = Encoder::default();
        record.framed(body)?;
        self.file.write_all(&record.data)?;
        Ok(())
    }
}

/// Gives the number of whole records and the length of the log up to there.
fn replay_records(
    data: &[u8],
    replay: &mut impl FnMut(&[u8]) -> Result<()>,
) -> Result<(usize, usize)> {
    let mut input = Decoder::new(&data[HEADER..]);
    let mut records = 0;
    loop {
        let whole = data.len() - input.remaining();
        let Some(body) = next_record(&mut input) else {
            return Ok((records, whole));
        };
        replay(body)?;
        records += 1;
    }
}

fn next_record<'a>(input: &mut Decoder<'a>) -> Option<&'a [u8]> {
    let size = input.u32().ok()?;
    let crc = input.u32().ok()?;
    let body = input.take(size as usize).ok()?;
    (size > 0 && crc32fast::hash(body) == crc).then_some(body)
}

/// Cuts the last bytes off a log, for tests.
pub fn tear(path: &Path, bytes: u64) -> Result<()> {
    let file = OpenOptions::new().write(true).open(path)?;
    let size = file.metadata()?.len();
    file.set_len(size.saturating_sub(bytes))?;
    Ok(())
}

/// Flips every bit of one byte of a file, for tests.
pub fn damage(path: &Path, byte: u64) -> Result<()> {
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    let mut old = [0];
    file.seek(SeekFrom::Start(byte))?;
    file.read_exact(&mut old)?;
    file.seek(SeekFrom::Start(byte))?;
    file.write_all(&[!old[0]])?;
    Ok(())
}

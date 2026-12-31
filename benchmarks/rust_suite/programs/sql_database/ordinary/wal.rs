//! The write-ahead log file.

use std::fs::{File, OpenOptions};
use std::io::{BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::error::Result;
use crate::page::{Page, PAGE_SIZE};

const MAGIC: &[u8; 8] = b"AURAWAL1";
const HEADER_SIZE: u64 = 16;
const FRAME_SIZE: usize = 16 + PAGE_SIZE;

pub struct Wal {
    file: File,
    salt: u32,
    frames: u64,
    /// The frames of one commit, kept to reuse its memory.
    buffer: Vec<u8>,
}

impl Wal {
    /// Opens the log, applies its committed frames to `pages` and cuts the
    /// rest off.
    pub fn open(path: &Path, pages: &mut Vec<Box<Page>>) -> Result<Wal> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        let mut wal = Wal {
            file,
            salt: 1,
            frames: 0,
            buffer: Vec::new(),
        };
        match wal.read_salt()? {
            Some(salt) => {
                wal.salt = salt;
                wal.frames = wal.replay(pages)?;
                wal.cut()?;
            }
            None => wal.start(1)?,
        }
        Ok(wal)
    }

    fn read_salt(&mut self) -> Result<Option<u32>> {
        let mut header = Vec::new();
        (&mut self.file)
            .take(HEADER_SIZE)
            .read_to_end(&mut header)?;
        if header.len() < HEADER_SIZE as usize
            || !header.starts_with(MAGIC)
            || header[12..] != [0; 4]
        {
            return Ok(None);
        }
        Ok(Some(u32::from_le_bytes(header[8..12].try_into().unwrap())))
    }

    /// Returns the number of frames up to the last commit.
    fn replay(&mut self, pages: &mut Vec<Box<Page>>) -> Result<u64> {
        let mut reader = BufReader::with_capacity(64 * FRAME_SIZE, &self.file);
        let mut frame = [0; FRAME_SIZE];
        let mut pending = Vec::new();
        let (mut read, mut committed) = (0, 0);
        while read_whole(&mut reader, &mut frame)? {
            let field = |i: usize| u32::from_le_bytes(frame[4 * i..4 * i + 4].try_into().unwrap());
            if field(2) != self.salt || field(3) != frame_checksum(&frame) {
                break;
            }
            let page = Page(frame[16..].try_into().unwrap());
            pending.push((field(0) as usize, Box::new(page)));
            read += 1;
            let page_count = field(1) as usize;
            if page_count > 0 {
                pages.resize_with(page_count, || Box::new(Page::zeroed()));
                for (number, page) in pending.drain(..) {
                    if let Some(slot) = pages.get_mut(number) {
                        *slot = page;
                    }
                }
                committed = read;
            }
        }
        Ok(committed)
    }

    /// Ends the file after its last committed frame.
    fn cut(&mut self) -> Result<()> {
        let end = HEADER_SIZE + self.frames * FRAME_SIZE as u64;
        self.file.set_len(end)?;
        self.file.seek(SeekFrom::Start(end))?;
        Ok(())
    }

    /// Empties the log and gives it a new salt.
    fn start(&mut self, salt: u32) -> Result<()> {
        self.file.set_len(0)?;
        self.file.seek(SeekFrom::Start(0))?;
        let mut header = [0; HEADER_SIZE as usize];
        header[..8].copy_from_slice(MAGIC);
        header[8..12].copy_from_slice(&salt.to_le_bytes());
        self.file.write_all(&header)?;
        self.salt = salt;
        self.frames = 0;
        Ok(())
    }

    pub fn restart(&mut self) -> Result<()> {
        self.start(self.salt.wrapping_add(1))
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Appends one transaction. `page_count` is the size of the database
    /// after it.
    pub fn commit<'a>(
        &mut self,
        changed: impl ExactSizeIterator<Item = (u32, &'a Page)>,
        page_count: u32,
    ) -> Result<()> {
        let count = changed.len();
        self.buffer.clear();
        for (i, (number, page)) in changed.enumerate() {
            let start = self.buffer.len();
            let commit = if i + 1 == count { page_count } else { 0 };
            for field in [number, commit, self.salt, 0] {
                self.buffer.extend_from_slice(&field.to_le_bytes());
            }
            self.buffer.extend_from_slice(&page.0);
            let checksum = frame_checksum(&self.buffer[start..]);
            self.buffer[start + 12..start + 16].copy_from_slice(&checksum.to_le_bytes());
        }
        if let Err(error) = self.file.write_all(&self.buffer) {
            // A torn commit would hide the ones after it.
            self.cut()?;
            return Err(error.into());
        }
        self.frames += count as u64;
        Ok(())
    }
}

/// The CRC-32 of a frame without its checksum field.
fn frame_checksum(frame: &[u8]) -> u32 {
    let mut crc = Crc32::new();
    crc.update(&frame[..12]);
    crc.update(&frame[16..]);
    crc.finish()
}

/// Fills `buffer`, or returns false when the input ends first.
fn read_whole(reader: &mut impl Read, buffer: &mut [u8]) -> Result<bool> {
    match reader.read_exact(buffer) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// The CRC-32 that SPEC.md describes, one table lookup a byte.
#[derive(Clone, Copy)]
struct Crc32(u32);

impl Crc32 {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut byte = 0;
        while byte < 256 {
            let mut value = byte as u32;
            let mut bit = 0;
            while bit < 8 {
                value = if value & 1 == 1 {
                    (value >> 1) ^ 0xEDB8_8320
                } else {
                    value >> 1
                };
                bit += 1;
            }
            table[byte] = value;
            byte += 1;
        }
        table
    };

    fn new() -> Self {
        Crc32(u32::MAX)
    }

    fn update(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0 >> 8) ^ Self::TABLE[((self.0 ^ u32::from(byte)) & 0xFF) as usize];
        }
    }

    fn finish(self) -> u32 {
        !self.0
    }
}

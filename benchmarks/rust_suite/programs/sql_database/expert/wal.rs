//! The write-ahead log file.

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, IoSlice, Seek, SeekFrom, Write};
use std::path::Path;

use memmap2::Mmap;

use crate::error::{Error, Result};
use crate::page::{Page, PAGE_SIZE};

const MAGIC: &[u8; 8] = b"AURAWAL1";
const HEADER_SIZE: usize = 16;
const FRAME_SIZE: usize = 16 + PAGE_SIZE;
/// How many frames one system call takes.
const BATCH: usize = 64;

pub struct Wal {
    file: File,
    salt: u32,
    frames: u64,
}

impl Wal {
    /// Opens the log, applies its committed frames to `pages` and cuts the
    /// rest off.
    pub fn open(path: &Path, pages: &mut Vec<Page>) -> Result<Wal> {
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
        };
        let length = wal.file.metadata()?.len();
        let mut valid = false;
        if length >= HEADER_SIZE as u64 {
            // SAFETY: the map is dropped before this process changes the file,
            // and no other process may use an open database.
            let log = unsafe { Mmap::map(&wal.file)? };
            if log.starts_with(MAGIC) && log[12..16] == [0; 4] {
                valid = true;
                wal.salt = u32_at(&log, 8);
                wal.frames = replay(&log[HEADER_SIZE..], wal.salt, pages) as u64;
            }
        }
        if valid {
            wal.cut()?
        } else {
            wal.start(1)?
        }
        Ok(wal)
    }

    /// Ends the file after its last committed frame.
    fn cut(&mut self) -> Result<()> {
        let end = HEADER_SIZE as u64 + self.frames * FRAME_SIZE as u64;
        self.file.set_len(end)?;
        self.file.seek(SeekFrom::Start(end))?;
        Ok(())
    }

    /// Empties the log and gives it a new salt. Writing the header first
    /// already ends the old log. The file never gets the length 0, after which
    /// ext4 would write it to the disk when it is closed.
    fn start(&mut self, salt: u32) -> Result<()> {
        let mut header = [0; HEADER_SIZE];
        header[..8].copy_from_slice(MAGIC);
        header[8..12].copy_from_slice(&salt.to_le_bytes());
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&header)?;
        self.salt = salt;
        self.frames = 0;
        self.cut()
    }

    pub fn restart(&mut self) -> Result<()> {
        self.start(self.salt.wrapping_add(1))
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Appends one transaction. `changed` ascends and is not empty.
    pub fn commit(&mut self, pages: &[Page], changed: &[u32]) -> Result<()> {
        let last = changed[changed.len() - 1];
        for batch in changed.chunks(BATCH) {
            // The pages are written from where they are, without a copy.
            let mut headers = [[0; 16]; BATCH];
            let mut slices = [IoSlice::new(&[]); 2 * BATCH];
            for (&number, header) in batch.iter().zip(&mut headers) {
                let page_count = if number == last {
                    pages.len() as u32
                } else {
                    0
                };
                header[..4].copy_from_slice(&number.to_le_bytes());
                header[4..8].copy_from_slice(&page_count.to_le_bytes());
                header[8..12].copy_from_slice(&self.salt.to_le_bytes());
                let checksum = checksum(&header[..12], &pages[number as usize].0);
                header[12..].copy_from_slice(&checksum.to_le_bytes());
            }
            for ((&number, header), pair) in
                batch.iter().zip(&headers).zip(slices.chunks_exact_mut(2))
            {
                pair[0] = IoSlice::new(header);
                pair[1] = IoSlice::new(&pages[number as usize].0);
            }
            if let Err(error) = write_all_vectored(&self.file, &mut slices[..2 * batch.len()]) {
                // A torn commit would hide the ones after it.
                self.cut()?;
                return Err(error);
            }
        }
        self.frames += changed.len() as u64;
        Ok(())
    }
}

fn write_all_vectored(mut file: &File, mut slices: &mut [IoSlice]) -> Result<()> {
    while !slices.is_empty() {
        match file.write_vectored(slices) {
            Ok(0) => return Err(Error::Io),
            Ok(written) => IoSlice::advance_slices(&mut slices, written),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// Applies the frames up to the last commit and returns their number. Only
/// the last copy of each page is read into memory.
fn replay(log: &[u8], salt: u32, pages: &mut Vec<Page>) -> usize {
    const NONE: u32 = u32::MAX;
    let (frames, _) = log.as_chunks::<FRAME_SIZE>();
    // The frame that holds each page.
    let mut newest = vec![NONE; pages.len()];
    let mut committed = 0;
    for (position, frame) in frames.iter().enumerate() {
        if u32_at(frame, 8) != salt || u32_at(frame, 12) != checksum(&frame[..12], &frame[16..]) {
            break;
        }
        let page_count = u32_at(frame, 4) as usize;
        if page_count == 0 {
            continue;
        }
        pages.truncate(page_count);
        newest.resize(page_count, NONE);
        for (at, frame) in frames[committed..=position].iter().enumerate() {
            if let Some(slot) = newest.get_mut(u32_at(frame, 0) as usize) {
                *slot = (committed + at) as u32;
            }
        }
        committed = position + 1;
    }
    pages.resize_with(newest.len(), Page::zeroed);
    for (page, &position) in pages.iter_mut().zip(&newest) {
        if position != NONE {
            page.0.copy_from_slice(&frames[position as usize][16..]);
        }
    }
    committed
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

/// The CRC-32 of a frame without its checksum field.
fn checksum(header: &[u8], page: &[u8]) -> u32 {
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(header);
    hasher.update(page);
    hasher.finalize()
}

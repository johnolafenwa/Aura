//! Frames, the messages between clients and the service.

use std::io::{self, Read, Write};

pub const HELLO: u8 = 1;
pub const NEXT: u8 = 2;
pub const POSITION: u8 = 3;
pub const STATS: u8 = 4;
pub const BYE: u8 = 5;
pub const ROUTE: u8 = 6;
pub const WELCOME: u8 = 129;
pub const BATCH: u8 = 130;
pub const END: u8 = 131;
pub const POSITION_IS: u8 = 132;
pub const STATS_ARE: u8 = 133;
pub const GOODBYE: u8 = 134;
pub const ADDRESS: u8 = 135;
pub const ERROR: u8 = 136;

const HEADER: usize = 12;
const MAGIC: &[u8] = b"DL";
const VERSION: u8 = 1;
const MOST_BYTES: usize = 16_777_216;

pub struct Frame {
    pub kind: u8,
    pub payload: Vec<u8>,
}

pub enum ReadError {
    /// The connection has ended or is too slow.
    Gone,
    /// The frame is wrong, with the detail of its fault.
    Bad(&'static str),
}

impl From<io::Error> for ReadError {
    fn from(_: io::Error) -> Self {
        ReadError::Gone
    }
}

pub fn read(link: &mut impl Read) -> Result<Frame, ReadError> {
    let mut header = [0; HEADER];
    link.read_exact(&mut header)?;
    let number = |at: usize| u32::from_le_bytes(header[at..at + 4].try_into().unwrap());
    let size = number(4) as usize;
    if &header[..2] != MAGIC {
        return Err(ReadError::Bad("magic"));
    }
    if header[2] != VERSION {
        return Err(ReadError::Bad("version"));
    }
    if size > MOST_BYTES {
        return Err(ReadError::Bad("length"));
    }
    let mut payload = vec![0; size];
    link.read_exact(&mut payload)?;
    if crc32fast::hash(&payload) != number(8) {
        return Err(ReadError::Bad("checksum"));
    }
    Ok(Frame {
        kind: header[3],
        payload,
    })
}

pub fn encode(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER + payload.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&[VERSION, kind]);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&crc32fast::hash(payload).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

pub fn write(link: &mut impl Write, kind: u8, payload: &[u8]) -> io::Result<()> {
    link.write_all(&encode(kind, payload))
}

pub fn next_payload(count: u32, received: u64) -> Vec<u8> {
    [&count.to_le_bytes()[..], &received.to_le_bytes()].concat()
}

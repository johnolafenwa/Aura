//! Files of encoded documents.

use crate::encoder::Encoded;
use crate::error::{Error, Result};

const MAGIC: &[u8; 4] = b"ATID";
const VERSION: u32 = 1;
const HEADER: usize = 16;

pub fn write(encoded: &Encoded, vocab: usize) -> Vec<u8> {
    let numbers = encoded.documents + encoded.tokens;
    let mut out = Vec::with_capacity(HEADER + 4 * numbers + 4);
    out.extend_from_slice(MAGIC);
    for number in [VERSION, vocab as u32, encoded.documents as u32] {
        out.extend_from_slice(&number.to_le_bytes());
    }
    for block in &encoded.blocks {
        let start = out.len();
        out.resize(start + 4 * block.len(), 0);
        for (bytes, number) in out[start..].chunks_exact_mut(4).zip(block) {
            bytes.copy_from_slice(&number.to_le_bytes());
        }
    }
    let crc = crc32fast::hash(&out);
    out.extend_from_slice(&crc.to_le_bytes());
    out
}

fn number(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes.try_into().expect("a number is 4 bytes"))
}

/// The ids of each document, as the file holds them. Whether they are below
/// the size of the vocabulary is for `decode_all` to find.
pub fn read(bytes: &[u8], vocab: usize) -> Result<Vec<&[u8]>> {
    if bytes.len() < HEADER + 4 || !bytes.starts_with(MAGIC) || number(&bytes[4..8]) != VERSION {
        return Err(Error::Format);
    }
    let (data, crc) = bytes.split_at(bytes.len() - 4);
    if crc32fast::hash(data) != number(crc) {
        return Err(Error::Corrupt);
    }
    let mut rest = &data[HEADER..];
    let mut documents = Vec::new();
    for _ in 0..number(&data[12..16]) {
        let (count, tail) = rest.split_at_checked(4).ok_or(Error::Format)?;
        let (ids, tail) = tail
            .split_at_checked(4 * number(count) as usize)
            .ok_or(Error::Format)?;
        documents.push(ids);
        rest = tail;
    }
    if !rest.is_empty() {
        return Err(Error::Format);
    }
    if number(&data[8..12]) as usize != vocab {
        return Err(Error::Mismatch);
    }
    Ok(documents)
}

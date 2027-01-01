//! Files of encoded documents.

use crate::error::{Error, Result};
use crate::vocabulary::Id;

const MAGIC: &[u8; 4] = b"ATID";
const VERSION: u32 = 1;
const HEADER: usize = 16;

pub fn write(documents: &[Vec<Id>], vocab: usize) -> Vec<u8> {
    let numbers: usize = documents.iter().map(|ids| ids.len() + 1).sum();
    let mut out = Vec::with_capacity(HEADER + 4 * numbers + 4);
    out.extend_from_slice(MAGIC);
    let header = [VERSION, vocab as u32, documents.len() as u32];
    let body = documents
        .iter()
        .flat_map(|ids| std::iter::once(ids.len() as u32).chain(ids.iter().copied()));
    for number in header.into_iter().chain(body) {
        out.extend_from_slice(&number.to_le_bytes());
    }
    let crc = crc32fast::hash(&out);
    out.extend_from_slice(&crc.to_le_bytes());
    out
}

fn number(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes.try_into().expect("a number is 4 bytes"))
}

pub fn read(bytes: &[u8], vocab: usize) -> Result<Vec<Vec<Id>>> {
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
        documents.push(ids.chunks_exact(4).map(number).collect::<Vec<Id>>());
        rest = tail;
    }
    if !rest.is_empty() {
        return Err(Error::Format);
    }
    if number(&data[8..12]) as usize != vocab {
        return Err(Error::Mismatch);
    }
    if documents.iter().flatten().any(|&id| id as usize >= vocab) {
        return Err(Error::Id);
    }
    Ok(documents)
}

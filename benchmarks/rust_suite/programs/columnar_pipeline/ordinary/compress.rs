//! The byte compression of chunk bodies.

use crate::bytes::{put_varint, ByteReader};
use crate::error::{Error, Result};

const TABLE_BITS: u32 = 12;
const MIN_MATCH: usize = 4;
const MAX_DISTANCE: usize = 65_535;

pub fn compress(body: &[u8]) -> Vec<u8> {
    let word = |at: usize| u32::from_le_bytes([body[at], body[at + 1], body[at + 2], body[at + 3]]);
    let mut out = Vec::with_capacity(body.len() / 2);
    let mut table = [None; 1 << TABLE_BITS];
    let mut literals_from = 0;
    let mut i = 0;
    while i + MIN_MATCH <= body.len() {
        let current = word(i);
        let slot = (current.wrapping_mul(2_654_435_761) >> (32 - TABLE_BITS)) as usize;
        let candidate: Option<usize> = table[slot].replace(i);
        match candidate {
            Some(from) if i - from <= MAX_DISTANCE && word(from) == current => {
                let more = body[i + MIN_MATCH..].iter().zip(&body[from + MIN_MATCH..]);
                let length = MIN_MATCH + more.take_while(|(a, b)| a == b).count();
                put_literals(&mut out, &body[literals_from..i]);
                put_varint(&mut out, length as u64 - 3);
                out.extend_from_slice(&((i - from) as u16).to_le_bytes());
                i += length;
                literals_from = i;
            }
            _ => i += 1,
        }
    }
    put_literals(&mut out, &body[literals_from..]);
    put_varint(&mut out, 0);
    out
}

fn put_literals(out: &mut Vec<u8>, literals: &[u8]) {
    put_varint(out, literals.len() as u64);
    out.extend_from_slice(literals);
}

pub fn decompress(stored: &[u8], length: usize) -> Result<Vec<u8>> {
    let mut reader = ByteReader::new(stored);
    let mut body = Vec::with_capacity(length);
    loop {
        body.extend_from_slice(reader.text()?);
        let copied = reader.varint()?;
        if copied == 0 {
            break;
        }
        let distance = usize::from(reader.u16()?);
        let count = usize::try_from(copied).ok().and_then(|n| n.checked_add(3));
        let count = count
            .filter(|n| body.len() + n <= length)
            .ok_or(Error::Corrupt)?;
        if distance == 0 || distance > body.len() {
            return Err(Error::Corrupt);
        }
        let from = body.len() - distance;
        if distance >= count {
            body.extend_from_within(from..from + count);
        } else {
            // The copy reads bytes that it has written itself.
            for at in from..from + count {
                body.push(body[at]);
            }
        }
    }
    if body.len() == length && reader.is_empty() {
        Ok(body)
    } else {
        Err(Error::Corrupt)
    }
}

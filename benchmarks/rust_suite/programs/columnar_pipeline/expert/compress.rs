//! The byte compression of chunk bodies.

use crate::bytes::{put_short, put_varint, ByteReader};
use crate::error::{Error, Result};

const TABLE_BITS: u32 = 12;
const MIN_MATCH: usize = 4;
const MAX_DISTANCE: usize = 65_535;

/// Compresses the body into `out`, and gives false as soon as it is clear that
/// the result would not be stored.
pub fn compress(body: &[u8], out: &mut Vec<u8>) -> bool {
    out.clear();
    let limit = body.len() * 7 / 8;
    let positions = body.len().saturating_sub(MIN_MATCH - 1);
    // SAFETY: callers pass positions below `positions`.
    let word = |at: usize| unsafe {
        debug_assert!(at < positions);
        body.as_ptr().add(at).cast::<u32>().read_unaligned()
    };
    // The table needs no mark for unset entries. A match with position 0
    // means that the words there are equal, so the entry for them was set to 0
    // at the start, and nothing has replaced it.
    let mut table = [0u32; 1 << TABLE_BITS];
    let mut literals_from = 0;
    let mut i = 1;
    loop {
        // Literals up to here would already make the result too large.
        let end = positions.min(literals_from + (limit + 1).saturating_sub(out.len()));
        let from = loop {
            if i >= end {
                break None;
            }
            let current = word(i);
            let slot = u32::from_le(current).wrapping_mul(2_654_435_761) >> (32 - TABLE_BITS);
            let candidate = table[slot as usize] as usize;
            table[slot as usize] = i as u32;
            if word(candidate) == current && i - candidate <= MAX_DISTANCE {
                break Some(candidate);
            }
            i += 1;
        };
        let Some(from) = from else { break };
        let length = MIN_MATCH + common_prefix(&body[from + MIN_MATCH..], &body[i + MIN_MATCH..]);
        put_varint(out, (i - literals_from) as u64);
        put_short(out, &body[literals_from..i]);
        put_varint(out, length as u64 - 3);
        out.extend_from_slice(&((i - from) as u16).to_le_bytes());
        i += length;
        literals_from = i;
    }
    if out.len() + (body.len() - literals_from) > limit {
        return false;
    }
    put_varint(out, (body.len() - literals_from) as u64);
    out.extend_from_slice(&body[literals_from..]);
    put_varint(out, 0);
    out.len() <= limit
}

/// How many bytes at the start of both are equal. `b` is the shorter one.
fn common_prefix(a: &[u8], b: &[u8]) -> usize {
    let mut length = 0;
    for (a, b) in a.chunks_exact(8).zip(b.chunks_exact(8)) {
        let difference = u64::from_le_bytes(a.try_into().expect("8 bytes"))
            ^ u64::from_le_bytes(b.try_into().expect("8 bytes"));
        if difference != 0 {
            return length + difference.trailing_zeros() as usize / 8;
        }
        length += 8;
    }
    length
        + a[length..]
            .iter()
            .zip(&b[length..])
            .take_while(|(a, b)| a == b)
            .count()
}

/// Copies are made in steps of this many bytes, so they may write that much
/// beyond their end.
const STEP: usize = 16;

pub fn decompress(stored: &[u8], length: usize) -> Result<Vec<u8>> {
    let mut reader = ByteReader::new(stored);
    let mut body: Vec<u8> = Vec::with_capacity(length + STEP);
    let start = body.as_mut_ptr();
    let mut done = 0;
    loop {
        let literals = reader.text()?;
        if literals.len() > length - done {
            return Err(Error::Corrupt);
        }
        // SAFETY: the literals fit before `length`, and `STEP` more bytes
        // follow it. The long copy is used only when the source has them too.
        unsafe {
            let to = start.add(done);
            if literals.len() <= STEP && reader.rest().len() >= STEP {
                to.copy_from_nonoverlapping(literals.as_ptr(), STEP);
            } else {
                to.copy_from_nonoverlapping(literals.as_ptr(), literals.len());
            }
        }
        done += literals.len();
        let copied = reader.varint()?;
        if copied == 0 {
            break;
        }
        let distance = usize::from(reader.u16()?);
        let count = usize::try_from(copied).ok().and_then(|n| n.checked_add(3));
        let count = count
            .filter(|n| *n <= length - done)
            .ok_or(Error::Corrupt)?;
        if distance == 0 || distance > done {
            return Err(Error::Corrupt);
        }
        // SAFETY: the copy ends before `length` and may write `STEP` bytes
        // more. It starts at bytes that are written.
        unsafe {
            let mut to = start.add(done);
            let mut from = to.sub(distance);
            let end = to.add(count);
            if distance >= STEP {
                while to < end {
                    to.copy_from_nonoverlapping(from, STEP);
                    to = to.add(STEP);
                    from = from.add(STEP);
                }
            } else if distance == 1 {
                to.write_bytes(*from, count);
            } else {
                while to < end {
                    *to = *from;
                    to = to.add(1);
                    from = from.add(1);
                }
            }
        }
        done += count;
    }
    if done != length || !reader.is_empty() {
        return Err(Error::Corrupt);
    }
    // SAFETY: all bytes up to `length` are written.
    unsafe { body.set_len(length) };
    Ok(body)
}

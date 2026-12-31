//! Compose a short chain of literal replacements before native code runs.
//! Each pattern is one ASCII byte, so a match never crosses a replacement
//! boundary. Each result is at least as long as its input. Checking the
//! final size therefore catches any intermediate string over the limit.

use super::{reserved_string, string_too_long, Result, MAX_STRING_BYTES};
use crate::text::{Text, INLINE_CAPACITY};

/// Encode the replacements in the native program's constant data.
/// Each byte indexes a one-based offset into the payload. Zero copies
/// the original byte. A payload entry is a byte count and that many
/// UTF-8 bytes. Keep both the compiler work and the table bounded.
pub fn literal_replace_table(steps: &[(&str, &str)]) -> Option<Vec<u8>> {
    if !(2..=16).contains(&steps.len()) {
        return None;
    }
    let mut rules = Vec::<(u8, String)>::new();
    for &(from, to) in steps {
        let &[byte] = from.as_bytes() else {
            return None;
        };
        if to.is_empty() || to.len() > 255 {
            return None;
        }
        // A later step sees the text inserted by all earlier steps,
        // including those with the same pattern.
        let mut seen = false;
        for (key, output) in &mut rules {
            seen |= *key == byte;
            if output.contains(from) {
                *output = output.replace(from, to);
                if output.len() > 255 {
                    return None;
                }
            }
        }
        if !seen {
            rules.push((byte, to.to_owned()));
        }
    }
    let mut table = vec![0; 256];
    for (byte, to) in rules {
        table[byte as usize] = u8::try_from(table.len() - 255).ok()?;
        table.push(to.len() as u8);
        table.extend_from_slice(to.as_bytes());
    }
    Some(table)
}

/// Apply a table from [`literal_replace_table`]. The size pass also
/// detects unchanged text, which can share its original storage.
pub(crate) fn replace_from_table(text: &Text, table: &[u8]) -> Result<Text> {
    Ok(replace_view(text, table)?.unwrap_or_else(|| text.clone()))
}

/// Return None when the caller can use the original bytes unchanged.
pub(crate) fn replace_view(text: &str, table: &[u8]) -> Result<Option<Text>> {
    let plan = checked_replacement(text, table)?;
    if plan.first == text.len() {
        return Ok(None);
    }
    let mut output = if plan.len() <= INLINE_CAPACITY {
        Text::default()
    } else {
        reserved_string(Some(plan.len()))?.into()
    };
    plan.write_to(&mut output);
    Ok(Some(output))
}

/// Preflight a literal chain before changing a caller's output. A
/// failed replacement still belongs to the method, even when the
/// enclosing join has already exceeded its own limit.
pub(crate) fn checked_replacement<'a>(text: &'a str, table: &'a [u8]) -> Result<Replacement<'a>> {
    // Even a no-match replacement checks the allocation limit.
    if text.len() > MAX_STRING_BYTES {
        return Err(string_too_long());
    }
    let (offsets, data) = table.split_at(256);
    let mut len = text.len();
    let mut first = text.len();
    for (index, &byte) in text.as_bytes().iter().enumerate() {
        let at = offsets[byte as usize] as usize;
        if at != 0 {
            first = first.min(index);
            len = len
                .checked_add(data[at - 1] as usize - 1)
                .ok_or_else(string_too_long)?;
        }
    }
    if len > MAX_STRING_BYTES {
        return Err(string_too_long());
    }
    Ok(Replacement {
        text,
        offsets,
        data,
        len,
        first,
    })
}

pub(crate) struct Replacement<'a> {
    text: &'a str,
    offsets: &'a [u8],
    data: &'a [u8],
    len: usize,
    first: usize,
}

impl Replacement<'_> {
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// Write directly into the space reserved by the string or join.
    pub(crate) fn write_to(self, output: &mut Text) {
        debug_assert!(self.len <= output.capacity() - output.len());
        let Self {
            text,
            offsets,
            data,
            first,
            ..
        } = self;
        let mut last = 0;
        for (index, &byte) in text.as_bytes().iter().enumerate().skip(first) {
            let at = offsets[byte as usize] as usize;
            if at != 0 {
                let size = data[at - 1] as usize;
                if last != index {
                    output.push_str(&text[last..index]);
                }
                output.push_str(
                    std::str::from_utf8(&data[at..at + size]).expect("UTF-8 replacement"),
                );
                last = index + 1;
            }
        }
        output.push_str(&text[last..]);
    }
}

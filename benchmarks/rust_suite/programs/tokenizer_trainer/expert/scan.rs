//! Finds the bytes that JSON must escape.

#[inline(always)]
fn is_escaped(byte: u8) -> bool {
    byte < 0x20 || byte == b'"' || byte == b'\\'
}

/// The place of the first byte that JSON must escape, or the length.
#[inline]
pub fn to_escape(bytes: &[u8]) -> usize {
    // Blocks without one are skipped by code that the compiler vectorizes.
    let mut at = 0;
    for block in bytes.chunks_exact(32) {
        if block
            .iter()
            .fold(false, |any, &byte| any | is_escaped(byte))
        {
            break;
        }
        at += 32;
    }
    let rest = &bytes[at..];
    at + rest
        .iter()
        .position(|&byte| is_escaped(byte))
        .unwrap_or(rest.len())
}

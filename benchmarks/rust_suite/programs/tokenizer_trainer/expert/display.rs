//! How tokens, decoded text and ratios are shown.

use std::fmt::Write;

/// Bytes in quotes, with everything outside printable ASCII escaped.
pub fn show_bytes(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() + 2);
    out.push('"');
    for &byte in bytes {
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            0x20..=0x7E => out.push(char::from(byte)),
            _ => push_hex(&mut out, u32::from(byte)),
        }
    }
    out.push('"');
    out
}

/// Text in quotes, with control characters escaped.
pub fn show_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\0'..='\x1F' | '\x7F' => push_hex(&mut out, u32::from(c)),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

fn push_hex(out: &mut String, value: u32) {
    write!(out, "\\x{value:02x}").expect("writing to a string cannot fail");
}

/// `a / b` with `digits` decimals, rounded half up, computed in integers.
pub fn ratio(a: u64, b: u64, digits: u32) -> String {
    let width = digits as usize;
    let scale = 10u128.pow(digits);
    let (a, b) = (u128::from(a), u128::from(b));
    let rounded = if b == 0 {
        0
    } else {
        (2 * a * scale + b) / (2 * b)
    };
    format!("{}.{:0width$}", rounded / scale, rounded % scale)
}

//! Byte strings written as text with one visible character a byte, as GPT-2 does.

/// The character that stands for `byte`.
pub fn byte_char(byte: u8) -> char {
    let moved = match byte {
        0x00..=0x20 => u32::from(byte),
        0x7F..=0xA0 => u32::from(byte) - 0x7F + 0x21,
        0xAD => 0x43,
        _ => return char::from(byte),
    };
    char::from_u32(0x100 + moved).expect("U+0100 to U+0143 are characters")
}

/// The byte that `c` stands for.
pub fn char_byte(c: char) -> Option<u8> {
    match u32::from(c) {
        code @ (0x21..=0x7E | 0xA1..=0xAC | 0xAE..=0xFF) => u8::try_from(code).ok(),
        code @ 0x100..=0x120 => u8::try_from(code - 0x100).ok(),
        code @ 0x121..=0x142 => u8::try_from(code - 0x121 + 0x7F).ok(),
        0x143 => Some(0xAD),
        _ => None,
    }
}

/// Appends the bytes that a text of byte characters stands for.
pub fn append_bytes(text: &str, out: &mut Vec<u8>) -> Option<()> {
    for c in text.chars() {
        out.push(char_byte(c)?);
    }
    Some(())
}

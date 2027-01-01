//! Cuts text into the pre-tokens that training and encoding work on.

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Letter,
    Number,
    White,
    Other,
}

/// The class of a byte. All bytes of a non-ASCII character are letters, so
/// cutting between classes never cuts a character.
fn class(byte: u8) -> Class {
    match byte {
        b'A'..=b'Z' | b'a'..=b'z' | 0x80.. => Class::Letter,
        b'0'..=b'9' => Class::Number,
        b' ' | b'\n' => Class::White,
        _ => Class::Other,
    }
}

/// The pre-tokens of a text, in order. Together they are the whole text.
pub struct PreTokens<'a> {
    rest: &'a str,
}

pub fn pretokens(text: &str) -> PreTokens<'_> {
    PreTokens { rest: text }
}

/// The length of the run of `wanted` from `start`.
fn run(bytes: &[u8], start: usize, wanted: Class) -> usize {
    bytes[start..]
        .iter()
        .take_while(|&&byte| class(byte) == wanted)
        .count()
}

fn contraction(bytes: &[u8]) -> Option<usize> {
    match bytes {
        [b'\'', b's' | b't' | b'm' | b'd', ..] => Some(2),
        [b'\'', b'r' | b'v', b'e', ..] | [b'\'', b'l', b'l', ..] => Some(3),
        _ => None,
    }
}

fn first_length(bytes: &[u8]) -> usize {
    if let Some(length) = contraction(bytes) {
        return length;
    }
    let space = usize::from(bytes[0] == b' ');
    match bytes.get(space).map(|&byte| class(byte)) {
        Some(kind) if kind != Class::White => space + run(bytes, space, kind),
        _ => {
            let length = run(bytes, 0, Class::White);
            if length == bytes.len() || length == 1 {
                length
            } else {
                length - 1
            }
        }
    }
}

impl<'a> Iterator for PreTokens<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        if self.rest.is_empty() {
            return None;
        }
        let (token, rest) = self.rest.split_at(first_length(self.rest.as_bytes()));
        self.rest = rest;
        Some(token)
    }
}

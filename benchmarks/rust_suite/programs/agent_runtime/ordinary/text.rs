//! Small things done with texts: clipping, tokens, words and hashes.

/// The white space of the specification.
pub const SPACE: [char; 4] = [' ', '\t', '\n', '\r'];

pub fn trim(text: &str) -> &str {
    text.trim_matches(SPACE)
}

pub fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

/// The parts between line ends, without a last one that is empty.
pub fn lines(text: &str) -> std::str::SplitTerminator<'_, char> {
    text.split_terminator('\n')
}

/// The longest start of at most `limit` bytes that ends at a character boundary.
pub fn start_of(text: &str, limit: usize) -> &str {
    &text[..text.floor_char_boundary(limit)]
}

pub fn clip(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_string();
    }
    let kept = start_of(text, limit);
    format!("{kept}...[+{} bytes]", text.len() - kept.len())
}

/// What a text costs a model.
pub fn tokens(text: &str) -> i64 {
    let mut total = 0;
    let mut run = 0;
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 128 {
            run += 1;
        } else {
            total += (run + 3) / 4;
            run = 0;
            if !is_space(byte) {
                total += 1;
            }
        }
    }
    total + (run + 3) / 4
}

/// The 64-bit FNV-1a hash.
pub struct Fnv(u64);

impl Fnv {
    pub fn new() -> Fnv {
        Fnv(14695981039346656037)
    }

    pub fn add(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(1099511628211);
        }
    }

    pub fn finish(&self) -> u64 {
        self.0
    }
}

pub fn fnv(bytes: &[u8]) -> u64 {
    let mut hash = Fnv::new();
    hash.add(bytes);
    hash.finish()
}

/// The generator of random numbers.
#[derive(Clone, Debug)]
pub struct Generator {
    pub state: i64,
}

impl Generator {
    pub fn new(state: i64) -> Generator {
        Generator { state }
    }

    pub fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }

    pub fn below(&mut self, limit: i64) -> i64 {
        self.next() % limit
    }
}

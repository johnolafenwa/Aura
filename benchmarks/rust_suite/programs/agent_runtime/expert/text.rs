//! Small things done with texts: clipping, hashes and random numbers.

/// The white space of the specification.
pub const SPACE: [char; 4] = [' ', '\t', '\n', '\r'];

pub fn trim(text: &str) -> &str {
    text.trim_matches(SPACE)
}

#[inline]
pub fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

/// The parts between line ends, without a last one that is empty.
pub fn lines(text: &str) -> std::str::SplitTerminator<'_, char> {
    text.split_terminator('\n')
}

/// The longest runs without white space.
pub fn words(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let start = rest.bytes().position(|byte| !is_space(byte))?;
        let after = &rest[start..];
        let end = after.bytes().position(is_space).unwrap_or(after.len());
        rest = &after[end..];
        Some(&after[..end])
    })
}

/// The longest start of at most `limit` bytes that ends at a character boundary.
pub fn start_of(text: &str, limit: usize) -> &str {
    &text[..text.floor_char_boundary(limit)]
}

/// Adds `text`, or its start and a note when it is longer than `limit`.
pub fn write_clipped(text: &str, limit: usize, out: &mut Vec<u8>) {
    if text.len() <= limit {
        out.extend_from_slice(text.as_bytes());
        return;
    }
    let kept = start_of(text, limit);
    out.extend_from_slice(kept.as_bytes());
    out.extend_from_slice(b"...[+");
    crate::value::write_int((text.len() - kept.len()) as i64, out);
    out.extend_from_slice(b" bytes]");
}

pub fn clip(text: &str, limit: usize) -> String {
    let mut out = Vec::new();
    write_clipped(text, limit, &mut out);
    crate::value::into_text(out)
}

/// The 64-bit FNV-1a hash.
#[derive(Clone, Copy)]
pub struct Fnv(u64);

impl Fnv {
    pub fn new() -> Fnv {
        Fnv(14695981039346656037)
    }

    pub fn add(&mut self, bytes: &[u8]) {
        let mut hash = self.0;
        for &byte in bytes {
            hash = (hash ^ u64::from(byte)).wrapping_mul(1099511628211);
        }
        self.0 = hash;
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

    #[inline]
    pub fn next(&mut self) -> i64 {
        // Modulo 2^31 - 1 the high bits count like the low ones.
        let product = self.state * 48271;
        let folded = (product & 0x7fff_ffff) + (product >> 31);
        self.state = if folded >= 0x7fff_ffff {
            folded - 0x7fff_ffff
        } else {
            folded
        };
        self.state
    }

    pub fn below(&mut self, limit: i64) -> i64 {
        self.next() % limit
    }
}

/// Divides by one number many times.
pub struct Divisor {
    by: u64,
    inverse: u64,
}

impl Divisor {
    /// For a number from 1 to 2^32 - 1.
    pub fn new(by: i64) -> Divisor {
        Divisor {
            by: by as u64,
            inverse: (u64::MAX / by as u64).wrapping_add(1),
        }
    }

    /// The remainder of a number below 2^32, by a method of Lemire, Kaser and Kurz.
    #[inline]
    pub fn rest(&self, number: i64) -> i64 {
        let part = self.inverse.wrapping_mul(number as u64);
        ((u128::from(part) * u128::from(self.by)) >> 64) as i64
    }
}

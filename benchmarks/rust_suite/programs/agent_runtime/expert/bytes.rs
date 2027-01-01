//! Loops over bytes, 16 at a time where the processor can.

/// Where the first byte is that JSON has to escape: a quote, a `\` or one below 32.
pub fn find_special(bytes: &[u8]) -> usize {
    let mut at = 0;
    #[cfg(target_arch = "x86_64")]
    while let Some(chunk) = bytes[at..].first_chunk::<16>() {
        let found = simd::special(chunk);
        if found != 0 {
            return at + found.trailing_zeros() as usize;
        }
        at += 16;
    }
    let rest = bytes[at..].iter();
    at + rest
        .take_while(|&&byte| byte >= 32 && byte != b'"' && byte != b'\\')
        .count()
}

#[cfg(target_arch = "x86_64")]
mod simd {
    use std::arch::x86_64::*;

    fn load(chunk: &[u8; 16]) -> __m128i {
        // SAFETY: SSE2 is part of x86-64 and the 16 bytes are there.
        unsafe { _mm_loadu_si128(chunk.as_ptr().cast()) }
    }

    /// A bit for each byte that JSON has to escape.
    pub fn special(chunk: &[u8; 16]) -> u32 {
        let bytes = load(chunk);
        // SAFETY: SSE2 is part of x86-64.
        unsafe {
            let quote = _mm_cmpeq_epi8(bytes, _mm_set1_epi8(b'"' as i8));
            let slash = _mm_cmpeq_epi8(bytes, _mm_set1_epi8(b'\\' as i8));
            let control = _mm_cmpeq_epi8(_mm_min_epu8(bytes, _mm_set1_epi8(31)), bytes);
            _mm_movemask_epi8(_mm_or_si128(_mm_or_si128(quote, slash), control)) as u32
        }
    }

    /// A bit for each byte of a word, and one for each that is white space.
    pub fn classes(chunk: &[u8; 16]) -> (u32, u32) {
        let bytes = load(chunk);
        // SAFETY: SSE2 is part of x86-64.
        unsafe {
            // Whether bytes are in a range of `count` from `first`, by a signed comparison.
            let within = |bytes, first: u8, count: u8| {
                let moved = _mm_sub_epi8(bytes, _mm_set1_epi8((first ^ 0x80) as i8));
                _mm_cmplt_epi8(moved, _mm_set1_epi8((count ^ 0x80) as i8))
            };
            let equal = |byte: u8| _mm_cmpeq_epi8(bytes, _mm_set1_epi8(byte as i8));
            let letter = within(_mm_or_si128(bytes, _mm_set1_epi8(0x20)), b'a', 26);
            let digit = within(bytes, b'0', 10);
            let high = _mm_cmplt_epi8(bytes, _mm_setzero_si128());
            let word = _mm_or_si128(_mm_or_si128(letter, digit), _mm_or_si128(high, equal(b'_')));
            let space = _mm_or_si128(
                _mm_or_si128(equal(b' '), equal(b'\n')),
                _mm_or_si128(equal(b'\t'), equal(b'\r')),
            );
            (
                _mm_movemask_epi8(word) as u32,
                _mm_movemask_epi8(space) as u32,
            )
        }
    }
}

/// Bits for up to 64 bytes: those of words, and those that count as a token by themselves.
fn masks(bytes: &[u8]) -> (u64, u64) {
    let (mut words, mut marks) = (0, 0);
    let mut at = 0;
    #[cfg(target_arch = "x86_64")]
    while let Some(chunk) = bytes[at..].first_chunk::<16>() {
        let (word, space) = simd::classes(chunk);
        words |= u64::from(word) << at;
        marks |= u64::from(!(word | space) & 0xffff) << at;
        at += 16;
    }
    for (at, &byte) in bytes.iter().enumerate().skip(at) {
        if byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 128 {
            words |= 1 << at;
        } else if !crate::text::is_space(byte) {
            marks |= 1 << at;
        }
    }
    (words, marks)
}

/// What a text costs a model.
pub fn tokens(text: &str) -> i64 {
    let mut total = 0;
    // The bytes of a word that the last block ended in.
    let mut open = 0;
    for block in text.as_bytes().chunks(64) {
        let (mut words, marks) = masks(block);
        total += i64::from(marks.count_ones());
        if open > 0 {
            let more = words.trailing_ones();
            open += i64::from(more);
            if more == 64 {
                continue;
            }
            words &= !((1u64 << more) - 1);
            total += (open + 3) / 4;
            open = 0;
        }
        while words != 0 {
            let start = words.trailing_zeros();
            let length = (words >> start).trailing_ones();
            if start + length == 64 {
                open = i64::from(length);
                break;
            }
            total += i64::from(length + 3) / 4;
            words &= !(((1u64 << length) - 1) << start);
        }
    }
    total + (open + 3) / 4
}

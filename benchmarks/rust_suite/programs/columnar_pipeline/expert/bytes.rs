//! Reading and writing the small pieces that files are made of.

use crate::error::{Error, Result};
use crate::simd::simd_fn;

/// Reads values from bytes that may be damaged.
pub struct ByteReader<'a> {
    rest: &'a [u8],
}

impl<'a> ByteReader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        ByteReader { rest: bytes }
    }

    pub fn rest(&self) -> &'a [u8] {
        self.rest
    }

    pub fn is_empty(&self) -> bool {
        self.rest.is_empty()
    }

    #[inline(always)]
    pub fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let (taken, rest) = self.rest.split_at_checked(count).ok_or(Error::Corrupt)?;
        self.rest = rest;
        Ok(taken)
    }

    pub fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let (taken, rest) = self.rest.split_first_chunk().ok_or(Error::Corrupt)?;
        self.rest = rest;
        Ok(*taken)
    }

    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    pub fn u16(&mut self) -> Result<u16> {
        self.array().map(u16::from_le_bytes)
    }

    pub fn u32(&mut self) -> Result<u32> {
        self.array().map(u32::from_le_bytes)
    }

    pub fn u64(&mut self) -> Result<u64> {
        self.array().map(u64::from_le_bytes)
    }

    pub fn i64(&mut self) -> Result<i64> {
        self.array().map(i64::from_le_bytes)
    }

    #[inline(always)]
    pub fn varint(&mut self) -> Result<u64> {
        if let [byte @ 0..=0x7f, rest @ ..] = self.rest {
            self.rest = rest;
            return Ok(u64::from(*byte));
        }
        self.long_varint()
    }

    #[inline(never)]
    fn long_varint(&mut self) -> Result<u64> {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let byte = self.u8()?;
            value |= u64::from(byte & 0x7f) << shift;
            if byte < 0x80 {
                return Ok(value);
            }
        }
        Err(Error::Corrupt)
    }

    /// A varint length and that many bytes.
    #[inline(always)]
    pub fn text(&mut self) -> Result<&'a [u8]> {
        let length = self.varint()?;
        self.take(usize::try_from(length).map_err(|_| Error::Corrupt)?)
    }
}

#[inline(always)]
pub fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

#[inline(always)]
pub fn varint_len(value: u64) -> usize {
    // Nine bits for every seven, which is exact up to 64 bits.
    (64 - (value | 1).leading_zeros() as usize) * 9 + 64 >> 6
}

#[inline(always)]
pub fn put_text(out: &mut Vec<u8>, text: &[u8]) {
    put_varint(out, text.len() as u64);
    put_short(out, text);
}

/// Adds short bytes without a call.
#[inline(always)]
pub fn put_short(out: &mut Vec<u8>, bytes: &[u8]) {
    let length = bytes.len();
    if length > 32 {
        out.extend_from_slice(bytes);
        return;
    }
    out.reserve(length);
    // SAFETY: there is room, and each case copies only within `length`. Copies
    // may overlap.
    unsafe {
        let (from, to) = (bytes.as_ptr(), out.as_mut_ptr().add(out.len()));
        let copy = |at: usize, count: usize| {
            to.add(at).copy_from_nonoverlapping(from.add(at), count);
        };
        if length >= 16 {
            copy(0, 16);
            copy(length - 16, 16);
        } else if length >= 8 {
            copy(0, 8);
            copy(length - 8, 8);
        } else if length >= 4 {
            copy(0, 4);
            copy(length - 4, 4);
        } else {
            for (index, byte) in bytes.iter().enumerate() {
                to.add(index).write(*byte);
            }
        }
        out.set_len(out.len() + length);
    }
}

#[inline(always)]
pub fn zigzag(value: i64) -> u64 {
    ((value << 1) ^ (value >> 63)) as u64
}

pub fn unzigzag(value: u64) -> i64 {
    (value >> 1) as i64 ^ -((value & 1) as i64)
}

/// The bits that `value` needs, 0 for 0.
pub fn bit_width(value: u64) -> u32 {
    64 - value.leading_zeros()
}

/// The bytes that `count` values of `width` bits take.
pub fn packed_len(count: usize, width: u32) -> usize {
    (count * width as usize).div_ceil(8)
}

/// A value of at most this many bits lies within 8 bytes, wherever it starts,
/// and leaves a bit of them free.
const EASY_WIDTH: u32 = 56;

simd_fn! {
    /// Packs `count` values of `width` bits, lowest bits first.
    pub fn pack(out: &mut Vec<u8>, count: usize, width: u32, value: impl Fn(usize) -> u64) {
        if width == 0 {
            return;
        }
        let length = packed_len(count, width);
        out.reserve(length + 8);
        let start = out.len();
        if width > EASY_WIDTH {
            let mut buffer = 0u128;
            let mut bits = 0;
            for index in 0..count {
                buffer |= u128::from(value(index)) << bits;
                bits += width;
                while bits >= 8 {
                    out.push(buffer as u8);
                    buffer >>= 8;
                    bits -= 8;
                }
            }
            if bits > 0 {
                out.push(buffer as u8);
            }
            return;
        }
        // SAFETY: every write starts within `length`, and there are 8 more
        // bytes behind it. The last write fills the last byte.
        unsafe {
            let to = out.as_mut_ptr().add(start);
            match width {
                ..=7 => pack_groups::<8>(to, count, width, value),
                ..=14 => pack_groups::<4>(to, count, width, value),
                ..=28 => pack_groups::<2>(to, count, width, value),
                _ => pack_groups::<1>(to, count, width, value),
            }
            out.set_len(start + length);
        }
    }
}

/// Packs values in groups of `N`, which together have at most `EASY_WIDTH` bits.
///
/// # Safety
/// There must be room for the packed values and 8 more bytes.
#[inline(always)]
unsafe fn pack_groups<const N: usize>(
    mut to: *mut u8,
    count: usize,
    width: u32,
    value: impl Fn(usize) -> u64,
) {
    let mut buffer = 0;
    let mut bits = 0;
    let mut put = |group: u64, group_width: u32| {
        buffer |= group << bits;
        // SAFETY: the caller has made room.
        unsafe {
            to.cast::<u64>().write_unaligned(buffer.to_le());
            bits += group_width;
            to = to.add(bits as usize / 8);
        }
        buffer >>= bits & !7;
        bits &= 7;
    };
    let whole = count / N * N;
    for start in (0..whole).step_by(N) {
        let shifted = |index: usize| value(start + index) << (index as u32 * width);
        put(
            (0..N).fold(0, |group, index| group | shifted(index)),
            N as u32 * width,
        );
    }
    (whole..count).for_each(|index| put(value(index), width));
}

/// What `unpack` can write.
pub trait Unpacked: Copy {
    const IS_HALF: bool;
    fn from_i64(value: i64) -> Self;
}

impl Unpacked for i64 {
    const IS_HALF: bool = false;
    fn from_i64(value: i64) -> i64 {
        value
    }
}

impl Unpacked for u32 {
    const IS_HALF: bool = true;
    fn from_i64(value: i64) -> u32 {
        value as u32
    }
}

/// Adds `count` numbers of `width` bits to `out`, each plus `base`, wrapping.
pub fn unpack<T: Unpacked>(
    bytes: &[u8],
    count: usize,
    width: u32,
    base: i64,
    out: &mut Vec<T>,
) -> Result<()> {
    if width > 64 || bytes.len() != packed_len(count, width) {
        return Err(Error::Corrupt);
    }
    if width == 0 {
        out.resize(out.len() + count, T::from_i64(base));
        return Ok(());
    }
    out.reserve(count + 8);
    let mut done = 0;
    #[cfg(target_arch = "x86_64")]
    if width <= EASY_WIDTH && crate::simd::has_avx2() {
        let to = out.spare_capacity_mut().as_mut_ptr().cast::<T>();
        // SAFETY: the processor has AVX2, and there is room for `count`.
        done = unsafe { unpack_avx2(bytes, count, width, base, to) };
        // SAFETY: the first `done` numbers are written.
        unsafe { out.set_len(out.len() + done) };
    }
    let mask = u64::MAX >> (64 - width);
    if width <= EASY_WIDTH {
        while done < count {
            let bit = done * width as usize;
            let Some(word) = bytes.get(bit / 8..).and_then(|rest| rest.first_chunk()) else {
                break;
            };
            let value = u64::from_le_bytes(*word) >> (bit % 8) & mask;
            out.push(T::from_i64(base.wrapping_add(value as i64)));
            done += 1;
        }
    }
    for index in done..count {
        let bit = index * width as usize;
        let mut value = 0u128;
        for (position, byte) in bytes[bit / 8..].iter().take(9).enumerate() {
            value |= u128::from(*byte) << (8 * position);
        }
        let value = (value >> (bit % 8)) as u64 & mask;
        out.push(T::from_i64(base.wrapping_add(value as i64)));
    }
    Ok(())
}

/// Unpacks as many numbers as it can in steps of 8, and gives how many. Eight
/// numbers take exactly `width` bytes, so all steps are the same.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn unpack_avx2<T: Unpacked>(
    bytes: &[u8],
    count: usize,
    width: u32,
    base: i64,
    out: *mut T,
) -> usize {
    use std::arch::x86_64::*;

    let width = width as usize;
    // For each pair of numbers: the first byte to load, the bytes to move to
    // two 64-bit lanes, and the bits to shift those by.
    let mut starts = [0; 4];
    let mut moves = [[0x80u8; 16]; 4];
    let mut shifts = [[0i64; 2]; 4];
    for number in 0..8 {
        let (pair, lane) = (number / 2, number % 2);
        let bit = number * width;
        if lane == 0 {
            starts[pair] = bit / 8;
        }
        let first = bit / 8 - starts[pair];
        for byte in 0..8 {
            if first + byte < 16 {
                moves[pair][8 * lane + byte] = (first + byte) as u8;
            }
        }
        shifts[pair][lane] = (bit % 8) as i64;
    }
    // SAFETY: the arrays have 32 bytes for each load. In the loop, all loads
    // end before `bytes` does, and all writes are below `count`.
    unsafe {
        let load = |from: *const u8| _mm256_loadu_si256(from.cast());
        let (move_low, move_high) = (
            load(moves.as_ptr().cast()),
            load(moves[2..].as_ptr().cast()),
        );
        let (shift_low, shift_high) = (
            load(shifts.as_ptr().cast()),
            load(shifts[2..].as_ptr().cast()),
        );
        let mask = _mm256_set1_epi64x((u64::MAX >> (64 - width)) as i64);
        let base = _mm256_set1_epi64x(base);
        let steps = if bytes.len() < starts[3] + 16 {
            0
        } else {
            ((bytes.len() - starts[3] - 16) / width + 1).min(count / 8)
        };
        let mut from = bytes.as_ptr();
        let mut to = out;
        for _ in 0..steps {
            let two = |a: usize, b: usize| {
                _mm256_loadu2_m128i(from.add(starts[b]).cast(), from.add(starts[a]).cast())
            };
            let low = _mm256_srlv_epi64(_mm256_shuffle_epi8(two(0, 1), move_low), shift_low);
            let high = _mm256_srlv_epi64(_mm256_shuffle_epi8(two(2, 3), move_high), shift_high);
            let low = _mm256_add_epi64(_mm256_and_si256(low, mask), base);
            let high = _mm256_add_epi64(_mm256_and_si256(high, mask), base);
            if T::IS_HALF {
                let (low, high) = (_mm256_castsi256_ps(low), _mm256_castsi256_ps(high));
                let halves = _mm256_castps_si256(_mm256_shuffle_ps::<0b10_00_10_00>(low, high));
                let ordered = _mm256_permute4x64_epi64::<0b11_01_10_00>(halves);
                _mm256_storeu_si256(to.cast(), ordered);
            } else {
                _mm256_storeu_si256(to.cast(), low);
                _mm256_storeu_si256(to.add(4).cast(), high);
            }
            from = from.add(width);
            to = to.add(8);
        }
        8 * steps
    }
}

/// Adds a byte of 0 or 1 for each of `count` bits.
pub fn unpack_bits(bytes: &[u8], count: usize, out: &mut Vec<u8>) -> Result<()> {
    const SPREAD: [[u8; 8]; 256] = {
        let mut spread = [[0; 8]; 256];
        let mut byte = 0;
        while byte < 256 {
            let mut bit = 0;
            while bit < 8 {
                spread[byte][bit] = (byte >> bit & 1) as u8;
                bit += 1;
            }
            byte += 1;
        }
        spread
    };
    if bytes.len() != count.div_ceil(8) {
        return Err(Error::Corrupt);
    }
    let end = out.len() + count;
    out.reserve(count + 8);
    bytes
        .iter()
        .for_each(|byte| out.extend_from_slice(&SPREAD[*byte as usize]));
    out.truncate(end);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_width() {
        let mut state = 41u64;
        for width in 0..=64u32 {
            for count in [0, 1, 7, 8, 9, 63, 64, 65, 200] {
                let mask = if width == 0 {
                    0
                } else {
                    u64::MAX >> (64 - width)
                };
                let values: Vec<u64> = (0..count)
                    .map(|_| {
                        state = state.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
                        (state ^ state >> 31) & mask
                    })
                    .collect();
                let mut expected = vec![0u8; packed_len(count, width)];
                for (index, value) in values.iter().enumerate() {
                    for bit in 0..width as usize {
                        let at = index * width as usize + bit;
                        expected[at / 8] |= ((value >> bit & 1) as u8) << (at % 8);
                    }
                }
                let mut packed = Vec::new();
                pack(&mut packed, count, width, |index| values[index]);
                assert_eq!(packed, expected, "{width} {count}");
                let mut halves: Vec<u32> = Vec::new();
                unpack(&packed, count, width, 5, &mut halves).unwrap();
                let expected: Vec<u32> = values.iter().map(|v| v.wrapping_add(5) as u32).collect();
                assert_eq!(halves, expected, "{width} {count}");
                let mut found: Vec<i64> = Vec::new();
                unpack(&packed, count, width, 5, &mut found).unwrap();
                let found: Vec<u64> = found.iter().map(|v| v.wrapping_sub(5) as u64).collect();
                assert_eq!(found, values, "{width} {count}");
            }
        }
        for bits in 0..64 {
            let slow = |value: u64| {
                let mut out = Vec::new();
                put_varint(&mut out, value);
                out.len()
            };
            for value in [1u64 << bits, (1u64 << bits) - 1, u64::MAX >> bits] {
                assert_eq!(varint_len(value), slow(value));
            }
        }
    }
}

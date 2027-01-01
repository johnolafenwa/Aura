//! How the values of a chunk become bytes, a few at a time.
//!
//! Whoever reads a chunk must give `ROOM` bytes that may be read behind its end.

use crate::binary::{self, Input};
use crate::error::{Error, Result};
use crate::texts;
use crate::value::LIMIT;
use multiversion::multiversion;
use std::cell::RefCell;

pub const PLAIN: u8 = 0;
pub const DELTA: u8 = 1;
pub const PACKED: u8 = 2;
pub const TEXTS: u8 = 3;
pub const WORDS: u8 = 4;
const WIDEST: u32 = 62;
pub const ROOM: usize = 16;
/// The bits that say that a varint goes on.
const MORE: u64 = 0x8080_8080_8080_8080;
/// The most bytes of a varint.
const LONGEST: usize = 10;

/// The number of bits of the largest packed number.
fn width_of(largest: u64) -> u32 {
    64 - largest.leading_zeros()
}

fn packed_size(count: usize, width: u32) -> usize {
    (count * width as usize).div_ceil(8)
}

/// Puts each 7 of the lowest 56 bits into a byte of its own.
fn spread(number: u64) -> u64 {
    let x = (number & 0x0FFF_FFFF) | (number & 0x00FF_FFFF_F000_0000) << 4;
    let x = (x & 0x0000_3FFF_0000_3FFF) | (x & 0x0FFF_C000_0FFF_C000) << 2;
    (x & 0x007F_007F_007F_007F) | (x & 0x3F80_3F80_3F80_3F80) << 1
}

/// Undoes `spread`, whatever the highest bit of each byte is.
fn gather(bytes: u64) -> u64 {
    let x = (bytes & 0x007F_007F_007F_007F) | (bytes & 0x7F00_7F00_7F00_7F00) >> 1;
    let x = (x & 0x0000_3FFF_0000_3FFF) | (x & 0x3FFF_0000_3FFF_0000) >> 2;
    (x & 0x0FFF_FFFF) | (x & 0x0FFF_FFFF_0000_0000) >> 4
}

/// The bytes of a varint, without a branch.
#[inline(always)]
fn varint_size(number: u64) -> u64 {
    let highest = u64::from(63 - (number | 1).leading_zeros());
    (highest * 9 + 73) >> 6
}

#[multiversion(targets(
    "x86_64+avx512f+avx512vl+avx512dq+avx512bw+avx512cd+avx2+bmi1+bmi2+lzcnt",
    "x86_64+avx2+bmi1+bmi2+lzcnt"
))]
fn range(numbers: &[i64]) -> (i64, i64) {
    numbers
        .iter()
        .fold((i64::MAX, i64::MIN), |(least, largest), &number| {
            (least.min(number), largest.max(number))
        })
}

/// The sizes of some numbers as varints, and of the differences between them.
#[multiversion(targets(
    "x86_64+avx512f+avx512vl+avx512dq+avx512bw+avx512cd+avx2+bmi1+bmi2+lzcnt",
    "x86_64+avx2+bmi1+bmi2+lzcnt"
))]
fn varint_sizes(numbers: &[i64]) -> (usize, usize) {
    let size = |number| varint_size(binary::zigzag(number));
    let plain: u64 = numbers.iter().map(|&number| size(number)).sum();
    let pairs = numbers.iter().zip(&numbers[1..]);
    let differences: u64 = pairs.map(|(&a, &b)| size(b.wrapping_sub(a))).sum();
    (plain as usize, differences as usize)
}

/// Adds numbers as zigzags.
#[inline(always)]
fn write_zigzags(out: &mut Vec<u8>, count: usize, numbers: impl Iterator<Item = i64>) {
    out.reserve(count * LONGEST + 8);
    let start = out.len();
    let mut size = start;
    let bytes = out.as_mut_ptr();
    for number in numbers.take(count) {
        let number = binary::zigzag(number);
        let length = varint_size(number) as usize;
        if length <= 8 {
            let more = MORE & ((1u64 << (8 * (length - 1))) - 1);
            // SAFETY: there is room for `LONGEST` bytes for each number, and 8 more.
            unsafe {
                let place = bytes.add(size).cast::<[u8; 8]>();
                place.write_unaligned((spread(number) | more).to_le_bytes());
            }
        } else {
            let mut rest = number;
            for at in 0..length {
                let more = if at + 1 < length { 0x80 } else { 0 };
                // SAFETY: as above.
                unsafe { bytes.add(size + at).write(rest as u8 & 0x7F | more) };
                rest >>= 7;
            }
        }
        size += length;
    }
    // SAFETY: the bytes up to here were written.
    unsafe { out.set_len(size) };
}

/// Adds the low `width` bits of each number.
#[inline(always)]
fn write_packed(out: &mut Vec<u8>, width: u32, count: usize, numbers: impl Iterator<Item = u64>) {
    let size = packed_size(count, width);
    out.reserve(size + 16);
    let start = out.len();
    let mut place = unsafe { out.as_mut_ptr().add(start) };
    let (mut buffer, mut bits) = (0u64, 0);
    if width > 0 {
        for number in numbers.take(count) {
            buffer |= number << bits;
            bits += width;
            if bits >= 64 {
                // SAFETY: the words written are at most `size / 8`, and one more below.
                unsafe {
                    place
                        .cast::<[u8; 8]>()
                        .write_unaligned(buffer.to_le_bytes());
                    place = place.add(8);
                }
                bits -= 64;
                buffer = number >> (width - bits);
            }
        }
    }
    // SAFETY: there is room for 16 bytes more, and all bytes up to `size` were written.
    unsafe {
        place
            .cast::<[u8; 8]>()
            .write_unaligned(buffer.to_le_bytes());
        out.set_len(start + size);
    }
}

/// What a chunk holds.
pub struct Written {
    pub encoding: u8,
    pub least: i64,
    pub largest: i64,
}

/// Writes numbers in the smallest encoding.
pub fn write_numbers(out: &mut Vec<u8>, numbers: &[i64]) -> Written {
    let Some(&first) = numbers.first() else {
        return Written {
            encoding: PLAIN,
            least: 0,
            largest: 0,
        };
    };
    let (least, largest) = range(numbers);
    let count = numbers.len();
    let width = width_of((largest - least) as u64);
    let size = |number| binary::varint_size(binary::zigzag(number));
    let packed = size(least) + 1 + packed_size(count, width);
    // The other two take a byte for each number or more.
    let encoding = if packed < count {
        PACKED
    } else {
        let (plain, differences) = varint_sizes(numbers);
        let delta = size(first) + differences;
        if plain <= delta && plain <= packed {
            PLAIN
        } else if delta <= packed {
            DELTA
        } else {
            PACKED
        }
    };
    match encoding {
        PLAIN => write_zigzags(out, count, numbers.iter().copied()),
        DELTA => {
            binary::write_zigzag(out, first);
            let pairs = numbers.iter().zip(&numbers[1..]);
            write_zigzags(out, count - 1, pairs.map(|(a, b)| b - a));
        }
        _ => {
            binary::write_zigzag(out, least);
            out.push(width as u8);
            let offsets = numbers.iter().map(|&number| (number - least) as u64);
            write_packed(out, width, count, offsets);
        }
    }
    Written {
        encoding,
        least,
        largest,
    }
}

/// Remembers which numbers came, and a code for each. It is emptied at no cost.
#[derive(Default)]
struct Codes {
    /// The round in which a number came last, and below it its code.
    marks: Vec<u64>,
    round: u32,
}

impl Codes {
    fn start(&mut self, size: usize) {
        if self.marks.len() < size {
            self.marks.resize(size.next_power_of_two(), 0);
        }
        self.round = self.round.wrapping_add(1);
        if self.round == 0 {
            self.marks.fill(0);
            self.round = 1;
        }
    }
}

thread_local! {
    static CODES: RefCell<Codes> = RefCell::default();
}

/// Writes texts in the smaller encoding and gives its code.
pub fn write_texts(out: &mut Vec<u8>, numbers: &[i64]) -> u8 {
    let Some(&highest) = numbers.iter().max() else {
        return TEXTS;
    };
    let mut codes: Vec<u64> = Vec::with_capacity(numbers.len());
    let mut words: Vec<&str> = Vec::new();
    let (mut plain, mut different) = (0, 0);
    CODES.with_borrow_mut(|known| {
        known.start(highest as usize + 1);
        let round = u64::from(known.round) << 32;
        for &number in numbers {
            let mark = &mut known.marks[number as usize];
            if *mark & !0xFFFF_FFFF != round {
                *mark = round | words.len() as u64;
                let word = texts::text(number);
                different += binary::varint_size(word.len() as u64) + word.len();
                words.push(word);
            }
            codes.push(*mark & 0xFFFF_FFFF);
        }
    });
    let count = numbers.len();
    let width = width_of(words.len() as u64 - 1);
    let packed =
        binary::varint_size(words.len() as u64) + different + 1 + packed_size(count, width);
    if words.len() == count {
        plain = different;
    } else {
        for &code in &codes {
            let size = words[code as usize].len();
            plain += binary::varint_size(size as u64) + size;
        }
    }
    if plain <= packed {
        out.reserve(plain);
        for &code in &codes {
            binary::write_string(out, words[code as usize]);
        }
        return TEXTS;
    }
    binary::write_varint(out, words.len() as u64);
    for word in words {
        binary::write_string(out, word);
    }
    out.push(width as u8);
    write_packed(out, width, count, codes.into_iter());
    WORDS
}

/// Whether an encoding is one for texts, or nothing when there is no such encoding.
pub fn is_for_texts(encoding: u8) -> Option<bool> {
    match encoding {
        PLAIN | DELTA | PACKED => Some(false),
        TEXTS | WORDS => Some(true),
        _ => None,
    }
}

/// The bytes of a chunk, with `ROOM` bytes behind them.
#[derive(Clone, Copy)]
pub struct Bytes<'a> {
    with_room: &'a [u8],
    size: usize,
}

impl<'a> Bytes<'a> {
    /// The part of some bytes that starts at `start`, or nothing when too few follow it.
    pub fn new(bytes: &'a [u8], start: usize, size: usize) -> Option<Self> {
        let with_room = bytes.get(start..)?;
        (size + ROOM <= with_room.len()).then_some(Bytes { with_room, size })
    }

    pub fn get(&self) -> &'a [u8] {
        &self.with_room[..self.size]
    }

    /// Goes to the place where an input, which reads the same bytes, is now.
    pub fn skip_to(&mut self, input: &Input) {
        let taken = self.size - input.left();
        self.with_room = &self.with_room[taken..];
        self.size -= taken;
    }

    /// The word at a place up to the end.
    #[inline(always)]
    fn word(&self, at: usize) -> u64 {
        debug_assert!(at <= self.size);
        // SAFETY: at least `ROOM` bytes follow the end, and every caller is at most there.
        let bytes = unsafe {
            self.with_room
                .as_ptr()
                .add(at)
                .cast::<[u8; 8]>()
                .read_unaligned()
        };
        u64::from_le_bytes(bytes)
    }
}

fn is_within_limit(number: i64) -> bool {
    (-LIMIT..=LIMIT).contains(&number)
}

/// The bits of the bytes that end a varint.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn mark_ends(block: &[u8; 64]) -> u64 {
    use std::arch::x86_64::*;
    let mut more = 0;
    for part in 0..4 {
        // SAFETY: every x86-64 has SSE2, and the block has 64 bytes.
        let mask =
            unsafe { _mm_movemask_epi8(_mm_loadu_si128(block.as_ptr().add(part * 16).cast())) };
        more |= u64::from(mask as u32) << (part * 16);
    }
    !more
}

#[cfg(not(target_arch = "x86_64"))]
fn mark_ends(block: &[u8; 64]) -> u64 {
    let ends = block.iter().rev();
    ends.fold(0, |ends, &byte| ends << 1 | u64::from(byte < 0x80))
}

/// Reads `count` zigzags that fill the bytes. With `SUMS` each is the difference from
/// the value before it.
fn read_zigzags<const SUMS: bool>(bytes: Bytes, count: usize, out: &mut Vec<i64>) -> Result<()> {
    if count > bytes.size {
        return Err(Error::Corrupt);
    }
    let first = out.len();
    out.reserve(count);
    let mut values = out.spare_capacity_mut()[..count].iter_mut();
    let (mut start, mut last) = (0, 0i64);
    // Whether a varint was too long for this loop, or a value too large.
    let mut is_odd = false;
    let (blocks, rest) = bytes.get().as_chunks::<64>();
    let mut tail = [0x80; 64];
    tail[..rest.len()].copy_from_slice(rest);
    'all: for (number, block) in blocks.iter().chain([&tail]).enumerate() {
        let mut ends = mark_ends(block);
        while ends != 0 {
            let end = number * 64 + ends.trailing_zeros() as usize;
            ends &= ends - 1;
            let Some(value) = values.next() else {
                // There are more varints than values.
                is_odd = true;
                break 'all;
            };
            let unused = 56 - 8 * (end - start) as i64;
            is_odd |= unused < 0;
            let word = bytes.word(start) << (unused & 63) >> (unused & 63);
            start = end + 1;
            let number = binary::unzigzag(gather(word));
            last = if SUMS {
                last.wrapping_add(number)
            } else {
                number
            };
            is_odd |= !is_within_limit(last);
            value.write(last);
        }
    }
    if is_odd || start != bytes.size || values.next().is_some() {
        return read_long_zigzags::<SUMS>(bytes.get(), count, out);
    }
    // SAFETY: a value was written to each of these places.
    unsafe { out.set_len(first + count) };
    Ok(())
}

/// Does what `read_zigzags` does, also when some varints have more than 8 bytes.
#[cold]
fn read_long_zigzags<const SUMS: bool>(
    bytes: &[u8],
    count: usize,
    out: &mut Vec<i64>,
) -> Result<()> {
    let mut input = Input::new(bytes);
    let mut last = 0i64;
    for _ in 0..count {
        let number = input.zigzag()?;
        last = match SUMS {
            true => last.checked_add(number).ok_or(Error::Corrupt)?,
            false => number,
        };
        if !is_within_limit(last) {
            return Err(Error::Corrupt);
        }
        out.push(last);
    }
    input.finish()
}

/// Reads `count` packed numbers of a width below 58 bits and adds `least` to each.
#[multiversion(targets(
    "x86_64+avx512f+avx512vl+avx512dq+avx512bw+avx512cd+avx2+bmi1+bmi2+lzcnt",
    "x86_64+avx2+bmi1+bmi2+lzcnt"
))]
fn unpack(bytes: Bytes, count: usize, width: u32, least: i64, out: &mut Vec<i64>) {
    let mask = (1u64 << width) - 1;
    let width = u64::from(width);
    out.extend((0..count as u64).map(|place| {
        let bit = place * width;
        let word = bytes.word((bit >> 3) as usize);
        least.wrapping_add((word >> (bit & 7) & mask) as i64)
    }));
}

/// Reads a width and `count` numbers of it, which fill the bytes, and adds `least` to
/// each.
fn read_packed(mut bytes: Bytes, count: usize, least: i64, out: &mut Vec<i64>) -> Result<()> {
    let mut input = Input::new(bytes.get());
    let width = u32::from(input.byte()?);
    if width > WIDEST || input.left() != packed_size(count, width) {
        return Err(Error::Corrupt);
    }
    bytes.skip_to(&input);
    // The bits that are left over are 0.
    let used = (count * width as usize) % 8;
    if used > 0 && bytes.get()[bytes.size - 1] >> used != 0 {
        return Err(Error::Corrupt);
    }
    if width <= 57 {
        unpack(bytes, count, width, least, out);
    } else {
        let mask = (1u64 << width) - 1;
        out.extend((0..count).map(|place| {
            let bit = place * width as usize;
            let (at, shift) = (bit / 8, bit % 8);
            let low = bytes.word(at) >> shift;
            let high = u64::from(bytes.with_room[at + 8]) << 1 << (63 - shift);
            least.wrapping_add(((low | high) & mask) as i64)
        }));
    }
    Ok(())
}

/// Reads `count` numbers, which fill the bytes.
pub fn read_numbers(
    mut bytes: Bytes,
    encoding: u8,
    count: usize,
    out: &mut Vec<i64>,
) -> Result<()> {
    match encoding {
        PLAIN => read_zigzags::<false>(bytes, count, out),
        DELTA => read_zigzags::<true>(bytes, count, out),
        PACKED => {
            let mut input = Input::new(bytes.get());
            let least = input.zigzag()?;
            bytes.skip_to(&input);
            let start = out.len();
            read_packed(bytes, count, least, out)?;
            let new = &out[start..];
            let (_, largest) = range(new);
            // `least` is in the limits, so no sum went around.
            if !is_within_limit(least) || !new.is_empty() && !is_within_limit(largest) {
                return Err(Error::Corrupt);
            }
            Ok(())
        }
        _ => Err(Error::Corrupt),
    }
}

/// Tells if some bytes are `count` varints of at most 5 bytes.
fn are_short_varints(bytes: &[u8], count: usize) -> bool {
    let (blocks, rest) = bytes.as_chunks::<64>();
    let mut tail = [0; 64];
    tail[..rest.len()].copy_from_slice(rest);
    let (mut ends, mut before, mut long) = (0, 0, 0);
    for block in blocks.iter().chain([&tail]) {
        let marks = mark_ends(block);
        ends += marks.count_ones() as usize;
        // A bit for each byte that is not the last of a varint, and those of the 4 before.
        let more = u128::from(!marks) << 4 | before;
        let two = more & more >> 1;
        long |= two & two >> 2 & more >> 4;
        before = more >> 64 & 15;
    }
    let last_ends = bytes.last().is_none_or(|&byte| byte < 0x80);
    last_ends && long == 0 && ends == count + 64 - rest.len()
}

/// Tells if `read_numbers` would work.
pub fn check_numbers(bytes: Bytes, encoding: u8, count: usize) -> Result<()> {
    // So few differences, each below 2^34 in size, have no sum above the limit.
    let few = count <= 1 << 20;
    match encoding {
        PLAIN | DELTA if few && are_short_varints(bytes.get(), count) => Ok(()),
        _ => read_numbers(bytes, encoding, count, &mut Vec::new()),
    }
}

/// Tells if `read_texts` would work.
pub fn check_texts(mut bytes: Bytes, encoding: u8, count: usize) -> Result<()> {
    let mut input = Input::new(bytes.get());
    let texts = match encoding {
        WORDS => input.count()?,
        _ => count,
    };
    if texts > count {
        return Err(Error::Corrupt);
    }
    for _ in 0..texts {
        input.string()?;
    }
    if encoding == TEXTS {
        return input.finish();
    }
    bytes.skip_to(&input);
    let mut places = Vec::with_capacity(count);
    read_packed(bytes, count, 0, &mut places)?;
    match places.iter().max() {
        Some(&largest) if largest >= texts as i64 => Err(Error::Corrupt),
        _ => Ok(()),
    }
}

/// Reads `count` texts, which fill the bytes, and adds their numbers.
pub fn read_texts(mut bytes: Bytes, encoding: u8, count: usize, out: &mut Vec<i64>) -> Result<()> {
    let mut input = Input::new(bytes.get());
    match encoding {
        TEXTS => {
            for _ in 0..count {
                out.push(texts::number(input.string()?));
            }
            input.finish()
        }
        WORDS => {
            let different = input.count()?;
            if different > count {
                return Err(Error::Corrupt);
            }
            let words = (0..different)
                .map(|_| input.string().map(texts::number))
                .collect::<Result<Vec<i64>>>()?;
            bytes.skip_to(&input);
            let start = out.len();
            read_packed(bytes, count, 0, out)?;
            for place in &mut out[start..] {
                *place = *words.get(*place as usize).ok_or(Error::Corrupt)?;
            }
            Ok(())
        }
        _ => Err(Error::Corrupt),
    }
}

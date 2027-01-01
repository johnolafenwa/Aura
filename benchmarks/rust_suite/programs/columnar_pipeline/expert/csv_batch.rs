//! The fast way to read CSV. It marks all commas, line ends and quotes of 64
//! bytes in one step, lists where the fields of a batch of records end, and
//! parses one column at a time from that list.

use std::cell::Cell;
use std::ops::Range;

use crate::date;
use crate::simd::simd_fn;
use crate::value::Arena;

/// Few enough for the list to stay in the first cache.
pub const BATCH_ROWS: usize = 512;

/// Zeros behind the text, so that loads may run over its end.
pub const PADDING: usize = 64;

/// Positions are counted from the start of a batch in 32 bits.
const LONGEST_BATCH: usize = 1 << 30;

/// Some plain records that follow each other. In a plain record the number of
/// fields is right, every quote is where it may be, and there is a line end.
pub struct Batch<'a> {
    /// The text and `PADDING` zeros.
    bytes: &'a [u8],
    text_len: usize,
    columns: usize,
    start: usize,
    /// Where each field ends, after one more item. Counting from 1, the first
    /// field starts at 1.
    ends: Vec<u32>,
    rows: usize,
}

/// One bit for each byte of a block, lowest first.
struct Marks {
    commas: u64,
    lines: u64,
    quotes: u64,
}

/// `Marks::new` in half the steps.
#[cfg(target_arch = "x86_64")]
#[inline]
#[target_feature(enable = "avx2")]
fn marks_avx2(block: &[u8; 64]) -> Marks {
    use std::arch::x86_64::*;
    // SAFETY: the block has two parts of 32 bytes.
    let [low, high] =
        [0, 32].map(|at| unsafe { _mm256_loadu_si256(block.as_ptr().add(at).cast()) });
    let marks = |byte: u8| {
        let byte = _mm256_set1_epi8(byte as i8);
        let [low, high] =
            [low, high].map(|part| _mm256_movemask_epi8(_mm256_cmpeq_epi8(part, byte)) as u32);
        u64::from(low) | u64::from(high) << 32
    };
    Marks {
        commas: marks(b','),
        lines: marks(b'\n'),
        quotes: marks(b'"'),
    }
}

impl Marks {
    #[inline(always)]
    fn new<const HAS_AVX2: bool>(block: &[u8; 64]) -> Marks {
        #[cfg(target_arch = "x86_64")]
        if HAS_AVX2 {
            // SAFETY: the caller knows that the processor has AVX2.
            return unsafe { marks_avx2(block) };
        }
        #[cfg(target_arch = "x86_64")]
        {
            use std::arch::x86_64::*;
            let (mut commas, mut lines, mut quotes) = (0, 0, 0);
            for part in 0..4 {
                // SAFETY: every x86-64 processor has SSE2, and the block has
                // four parts of 16 bytes.
                unsafe {
                    let bytes = _mm_loadu_si128(block.as_ptr().add(16 * part).cast());
                    let marks = |byte: u8| {
                        let equal = _mm_cmpeq_epi8(bytes, _mm_set1_epi8(byte as i8));
                        u64::from(_mm_movemask_epi8(equal) as u32) << (16 * part)
                    };
                    commas |= marks(b',');
                    lines |= marks(b'\n');
                    quotes |= marks(b'"');
                }
            }
            Marks {
                commas,
                lines,
                quotes,
            }
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            const LOW: u64 = 0x7f7f_7f7f_7f7f_7f7f;
            let marks = |byte: u8| {
                block
                    .chunks_exact(8)
                    .enumerate()
                    .fold(0, |all, (index, word)| {
                        let word = u64::from_le_bytes(word.try_into().expect("8 bytes"));
                        let other = word ^ (u64::from(byte) * 0x0101_0101_0101_0101);
                        // The high bit of each byte that is zero in `other`.
                        let equal = !(((other & LOW) + LOW) | other | LOW);
                        let bits = (equal >> 7).wrapping_mul(0x0102_0408_1020_4080) >> 56;
                        all | bits << (8 * index)
                    })
            };
            Marks {
                commas: marks(b','),
                lines: marks(b'\n'),
                quotes: marks(b'"'),
            }
        }
    }
}

/// The quotes of the blocks so far.
#[derive(Default)]
struct Quotes {
    /// All ones inside a quoted field.
    inside: u64,
    /// The last bit of these masks in the block before.
    may_open: u64,
    closed: u64,
}

impl Quotes {
    /// Gives the bytes inside quotes and those that show a misplaced quote.
    /// Two quotes inside a field close and open it again.
    #[inline(always)]
    fn block(&mut self, marks: &Marks) -> (u64, u64) {
        if marks.quotes == 0 && self.inside == 0 && self.closed == 0 {
            self.may_open = (marks.commas | marks.lines) >> 63;
            return (0, 0);
        }
        let mut inside = marks.quotes;
        for shift in [1, 2, 4, 8, 16, 32] {
            inside ^= inside << shift;
        }
        inside ^= self.inside;
        let opens = marks.quotes & inside;
        let closes = marks.quotes & !inside;
        let separators = (marks.commas | marks.lines) & !inside;
        let may_open = (separators | closes) << 1 | self.may_open;
        let after_close = closes << 1 | self.closed;
        self.inside = (inside as i64 >> 63) as u64;
        self.may_open = (separators | closes) >> 63;
        self.closed = closes >> 63;
        (
            inside,
            opens & !may_open | after_close & !(separators | opens),
        )
    }
}

/// Adds the ends of the fields of plain records from `start` on, and gives the
/// number of records.
fn find_ends(bytes: &[u8], start: usize, columns: usize, ends: &mut Vec<u32>) -> usize {
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
    fn avx2(bytes: &[u8], start: usize, columns: usize, ends: &mut Vec<u32>) -> usize {
        find_ends_in::<true>(bytes, start, columns, ends)
    }
    #[cfg(target_arch = "x86_64")]
    if crate::simd::has_avx2() {
        // SAFETY: the processor has the features.
        return unsafe { avx2(bytes, start, columns, ends) };
    }
    find_ends_in::<false>(bytes, start, columns, ends)
}

#[inline(always)]
fn find_ends_in<const HAS_AVX2: bool>(
    bytes: &[u8],
    start: usize,
    columns: usize,
    ends: &mut Vec<u32>,
) -> usize {
    let mut quotes = Quotes {
        may_open: 1,
        ..Quotes::default()
    };
    let most = 1 + BATCH_ROWS * columns;
    ends.clear();
    ends.reserve(most + 72);
    ends.push(0);
    let mut rows = 0;
    for (index, block) in bytes[start..].chunks_exact(64).enumerate() {
        if 64 * index >= LONGEST_BATCH {
            break;
        }
        let marks = Marks::new::<HAS_AVX2>(block.try_into().expect("64 bytes"));
        let (inside, misplaced) = quotes.block(&marks);
        let mut usable = !inside;
        if misplaced != 0 {
            usable &= (1 << misplaced.trailing_zeros()) - 1;
        }
        let separators = (marks.commas | marks.lines) & usable;
        let base = 64 * index as u32 + 1;
        let before = ends.len();
        let count = separators.count_ones() as usize;
        // SAFETY: there is room for 72 more after any number below `most`.
        unsafe {
            let to = ends.as_mut_ptr().add(before);
            let mut at = 0;
            let mut rest = separators;
            while at < count {
                // Most blocks have no more than this many.
                for _ in 0..12 {
                    to.add(at).write(base + rest.trailing_zeros());
                    rest &= rest.wrapping_sub(1);
                    at += 1;
                }
            }
            ends.set_len(before + count);
        }
        // A line must end after the last field of each record, and only there.
        let mut lines = marks.lines & usable;
        while lines != 0 {
            let line = lines.trailing_zeros();
            let fields = before + (separators & ((1 << line) - 1)).count_ones() as usize;
            if fields != (rows + 1) * columns
                || columns == 1 && is_empty_line(bytes, start, &ends[rows..])
            {
                return rows;
            }
            rows += 1;
            if rows == BATCH_ROWS {
                return rows;
            }
            lines &= lines - 1;
        }
        if misplaced != 0 || ends.len() > (rows + 1) * columns {
            break;
        }
    }
    rows
}

/// Whether the first field ends a line and is empty. That is a record with a
/// null only when there are other fields.
#[inline(never)]
fn is_empty_line(bytes: &[u8], start: usize, ends: &[u32]) -> bool {
    matches!(
        &bytes[start + ends[0] as usize..start + ends[1] as usize],
        b"\n" | b"\r\n"
    )
}

/// Which kind of number a column holds.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Number {
    Int,
    Dec,
}

/// Parses the fields of a column in steps of 8, as long as all of a step are
/// ordinary numbers of at most 8 bytes, or nulls that may be there. Gives the
/// number of the first field that it did not parse.
///
/// # Safety
/// `values` and `valid` must have room for all records from `from` on.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn read_numbers_avx2(
    batch: &Batch,
    column: usize,
    from: usize,
    kind: Number,
    valid: Option<*mut u8>,
    values: *mut i64,
) -> usize {
    use std::arch::x86_64::*;

    let stride = batch.columns;
    let zeros = _mm256_set1_epi8(b'0' as i8);
    // SAFETY: the ends are in the list, all fields are in the text, 8 bytes
    // follow each start, and there is room for the values.
    unsafe {
        let text = batch.bytes.as_ptr().add(batch.start);
        let mut row = from;
        while row + 8 <= batch.rows {
            // Many processors load eight values faster one by one than with
            // a gather instruction.
            let load = |from: *const i32| {
                let at = |index: usize| *from.add(index * stride);
                _mm256_setr_epi32(at(0), at(1), at(2), at(3), at(4), at(5), at(6), at(7))
            };
            let ends = batch.ends.as_ptr().add(row * stride + column).cast::<i32>();
            let starts = load(ends);
            let ends = _mm256_sub_epi32(load(ends.add(1)), _mm256_set1_epi32(1));
            let lengths = _mm256_sub_epi32(ends, starts);
            let is_null = _mm256_cmpeq_epi32(lengths, _mm256_setzero_si256());
            let is_long = _mm256_cmpgt_epi32(lengths, _mm256_set1_epi32(8));
            let mut odd = is_long;
            if valid.is_none() {
                odd = _mm256_or_si256(odd, is_null);
            }
            if kind == Number::Dec {
                // Shorter ones do not have a digit, the point and two digits.
                let is_short = _mm256_cmpgt_epi32(_mm256_set1_epi32(4), lengths);
                odd = _mm256_or_si256(odd, _mm256_andnot_si256(is_null, is_short));
            }

            // The digits of four numbers, one in each byte of a 64-bit lane,
            // the last one highest, and what shows that they are not digits.
            let digits = |first: usize, lengths: __m128i| {
                let word = |index: usize| {
                    let start = *batch
                        .ends
                        .as_ptr()
                        .add((row + first + index) * stride + column);
                    text.add(start as usize).cast::<i64>().read_unaligned()
                };
                let words = _mm256_setr_epi64x(word(0), word(1), word(2), word(3));
                let bits = _mm256_slli_epi64::<3>(_mm256_cvtepi32_epi64(lengths));
                // A shift of 64 bits gives 0, so nothing is left of a null.
                let words =
                    _mm256_sllv_epi64(words, _mm256_sub_epi64(_mm256_set1_epi64x(64), bits));
                if kind == Number::Int {
                    let filler = _mm256_srlv_epi64(zeros, bits);
                    let digits = _mm256_xor_si256(_mm256_or_si256(words, filler), zeros);
                    return (digits, _mm256_subs_epu8(digits, _mm256_set1_epi8(9)));
                }
                // The digits before the point move over it.
                let point = _mm256_and_si256(words, _mm256_set1_epi64x(0xff << 40));
                let is_null = _mm256_cmpeq_epi64(bits, _mm256_setzero_si256());
                let wanted =
                    _mm256_andnot_si256(is_null, _mm256_set1_epi64x(i64::from(b'.') << 40));
                let after = _mm256_and_si256(words, _mm256_set1_epi64x(0xffff << 48));
                let before = _mm256_and_si256(words, _mm256_set1_epi64x(0xff_ffff_ffff));
                let words = _mm256_or_si256(after, _mm256_slli_epi64::<8>(before));
                let used = _mm256_sub_epi64(bits, _mm256_set1_epi64x(8));
                let filler = _mm256_or_si256(
                    _mm256_srlv_epi64(zeros, used),
                    _mm256_and_si256(is_null, zeros),
                );
                let digits = _mm256_xor_si256(_mm256_or_si256(words, filler), zeros);
                let bad = _mm256_or_si256(
                    _mm256_subs_epu8(digits, _mm256_set1_epi8(9)),
                    _mm256_xor_si256(point, wanted),
                );
                (digits, bad)
            };
            let halves = |all: __m256i| {
                (
                    _mm256_castsi256_si128(all),
                    _mm256_extracti128_si256::<1>(all),
                )
            };
            let (low_lengths, high_lengths) = halves(lengths);
            let (low, low_bad) = digits(0, low_lengths);
            let (high, high_bad) = digits(4, high_lengths);
            odd = _mm256_or_si256(odd, _mm256_or_si256(low_bad, high_bad));
            if _mm256_testz_si256(odd, odd) == 0 {
                break;
            }

            let value = |digits: __m256i| {
                let pairs = _mm256_maddubs_epi16(digits, _mm256_set1_epi16(1 << 8 | 10));
                let fours = _mm256_madd_epi16(pairs, _mm256_set1_epi32(1 << 16 | 100));
                let first = _mm256_mul_epu32(fours, _mm256_set1_epi64x(10_000));
                _mm256_add_epi64(first, _mm256_srli_epi64::<32>(fours))
            };
            _mm256_storeu_si256(values.add(row).cast(), value(low));
            _mm256_storeu_si256(values.add(row + 4).cast(), value(high));
            if let Some(valid) = valid {
                let (low, high) = halves(is_null);
                let nulls = _mm_packs_epi16(_mm_packs_epi32(low, high), _mm_setzero_si128());
                _mm_storel_epi64(valid.add(row).cast(), _mm_add_epi8(nulls, _mm_set1_epi8(1)));
            }
            row += 8;
        }
        row
    }
}

impl<'a> Batch<'a> {
    pub fn new(bytes: &'a [u8], text_len: usize, columns: usize) -> Self {
        assert!(bytes.len() >= text_len + PADDING);
        Batch {
            bytes,
            text_len,
            columns,
            start: 0,
            ends: Vec::new(),
            rows: 0,
        }
    }

    /// Finds the plain records from a position on, up to one that is not or up
    /// to `BATCH_ROWS`, and gives how many there are.
    pub fn find(&mut self, start: usize) -> usize {
        self.start = start;
        self.rows = find_ends(self.bytes, start, self.columns, &mut self.ends);
        self.rows
    }

    /// The position after the records.
    pub fn end(&self) -> usize {
        self.start + self.ends[self.rows * self.columns] as usize
    }

    /// Parses the fields of a column and writes them to `values`, and to
    /// `valid` whether they are not null, if there is that. Clears `fits` for
    /// fields that do not fit.
    ///
    /// # Safety
    /// `values` and `valid` must have room for all records.
    #[inline(always)]
    pub unsafe fn read<T: Copy>(
        &self,
        column: usize,
        fits: &mut [u8],
        valid: Option<*mut u8>,
        values: *mut T,
        parse: impl Fn(Field<'a>) -> (T, bool),
    ) {
        assert!(fits.len() == self.rows && self.ends.len() > self.rows * self.columns);
        read_column(self, column, 0..self.rows, fits, valid, values, parse);
    }

    /// `read` for numbers.
    ///
    /// # Safety
    /// The same as for `read`.
    pub unsafe fn read_numbers(
        &self,
        column: usize,
        fits: &mut [u8],
        valid: Option<*mut u8>,
        values: *mut i64,
        kind: Number,
    ) {
        assert!(fits.len() == self.rows && self.ends.len() > self.rows * self.columns);
        let mut row = 0;
        while row < self.rows {
            #[cfg(target_arch = "x86_64")]
            // The last field may end with `\r`, which the fast steps do not
            // know.
            if column + 1 < self.columns && crate::simd::has_avx2() {
                // SAFETY: the processor has AVX2, and the caller has made room.
                row = unsafe { read_numbers_avx2(self, column, row, kind, valid, values) };
            }
            let end = if cfg!(target_arch = "x86_64") {
                row + 8
            } else {
                self.rows
            };
            let rows = row..end.min(self.rows);
            row = rows.end;
            match kind {
                Number::Int => read_column(self, column, rows, fits, valid, values, |field| {
                    field.without_quotes().int()
                }),
                Number::Dec => read_column(self, column, rows, fits, valid, values, |field| {
                    field.without_quotes().dec()
                }),
            }
        }
    }
}

simd_fn! {
    /// `Batch::read`, whose promises hold here too.
    fn read_column['a, T: Copy](
        batch: &Batch<'a>,
        column: usize,
        rows: Range<usize>,
        fits: &mut [u8],
        valid: Option<*mut u8>,
        values: *mut T,
        parse: impl Fn(Field<'a>) -> (T, bool),
    ) {
        let is_last = column + 1 == batch.columns;
        let text = &batch.bytes[batch.start..batch.text_len + PADDING];
        for (row, fits) in rows.clone().zip(&mut fits[rows]) {
            let at = row * batch.columns + column;
            // SAFETY: `find_ends` gave this many ends, all in the text, and
            // there is room for the rows.
            unsafe {
                let start = *batch.ends.get_unchecked(at) as usize;
                let mut end = *batch.ends.get_unchecked(at + 1) as usize - 1;
                if is_last {
                    // A line may end with `\r\n`.
                    end -= usize::from(end > start && *text.get_unchecked(end - 1) == b'\r');
                }
                let field = Field { text, start, end };
                let is_null = start == end;
                let (value, is_right) = parse(field);
                values.add(row).write(value);
                match valid {
                    Some(valid) => {
                        valid.add(row).write(u8::from(!is_null));
                        *fits &= u8::from(is_right | is_null);
                    }
                    None => *fits &= u8::from(is_right & !is_null),
                }
            }
        }
    }
}

/// A field of a plain record, with its quotes. `PADDING` more bytes follow the
/// text. The parsers give some value for an empty field, and take no branch
/// that depends on something that often changes from row to row.
#[derive(Clone, Copy)]
pub struct Field<'a> {
    text: &'a [u8],
    start: usize,
    end: usize,
}

impl<'a> Field<'a> {
    #[inline(always)]
    fn bytes(self) -> &'a [u8] {
        debug_assert!(self.start <= self.end && self.end <= self.text.len());
        // SAFETY: `find_ends` lists only such ranges.
        unsafe { self.text.get_unchecked(self.start..self.end) }
    }

    #[inline(always)]
    fn str(self) -> &'a str {
        // SAFETY: the file is UTF-8, and fields are cut next to ASCII bytes.
        unsafe { std::str::from_utf8_unchecked(self.bytes()) }
    }

    /// The first `N` bytes, and what follows the field when it is shorter.
    #[inline(always)]
    fn load<const N: usize>(self) -> [u8; N] {
        const { assert!(N <= PADDING) };
        // SAFETY: a field starts in the text, and `PADDING` bytes follow that.
        unsafe {
            self.text
                .as_ptr()
                .add(self.start)
                .cast::<[u8; N]>()
                .read_unaligned()
        }
    }

    /// The first bytes of at most 8, moved to the top, with zeros below them.
    #[inline(always)]
    fn top_word(self) -> u64 {
        let length = self.end - self.start;
        let word = u64::from_le_bytes(self.load());
        if length == 0 {
            0
        } else {
            word << ((64 - 8 * length) & 63)
        }
    }

    /// The part between quotes, for types that have none in their text form.
    #[inline(always)]
    pub fn without_quotes(self) -> Field<'a> {
        if self.load::<1>() == *b"\"" && self.end > self.start {
            return Field {
                start: self.start + 1,
                end: self.end - 1,
                ..self
            };
        }
        self
    }

    #[inline(always)]
    fn without_sign(self) -> (bool, Field<'a>) {
        let negative = self.load::<1>() == *b"-" && self.end > self.start;
        (
            negative,
            Field {
                start: self.start + usize::from(negative),
                ..self
            },
        )
    }

    #[inline(always)]
    pub fn int(self) -> (i64, bool) {
        let (negative, digits) = self.without_sign();
        let length = digits.end - digits.start;
        if length > 8 {
            return or_zero(crate::csv::parse_int(self.str()));
        }
        // A sign alone is no number, and the caller knows an empty field.
        let filler = ASCII_ZEROS.checked_shr(8 * length as u32).unwrap_or(0);
        let (value, is_right) = eight_digits(digits.top_word() | filler);
        (
            if negative { -value } else { value },
            is_right & (length > 0),
        )
    }

    #[inline(always)]
    pub fn dec(self) -> (i64, bool) {
        let (negative, digits) = self.without_sign();
        let length = digits.end - digits.start;
        let word = digits.top_word();
        // Nearly all have two digits after the point, or are empty.
        let has_two = (word >> 40) as u8 == b'.';
        if length > 8 || !(has_two | (self.start == self.end)) {
            return or_zero(crate::csv::parse_dec(self.str()));
        }
        // The digits before the point move over it.
        let joined = word & 0xffff_0000_0000_0000 | (word & 0x0000_00ff_ffff_ffff) << 8;
        let count = length.saturating_sub(1);
        let filler = ASCII_ZEROS.checked_shr(8 * count as u32).unwrap_or(0);
        let (value, is_right) = eight_digits(joined | filler);
        (
            if negative { -value } else { value },
            is_right & (length > 3),
        )
    }

    #[inline(always)]
    pub fn date(self, last: &Cell<([u8; 10], i64)>) -> (i64, bool) {
        let text = self.load::<10>();
        let has_length = self.end - self.start == 10;
        let (last_text, days) = last.get();
        if text == last_text || !has_length {
            return (days, has_length);
        }
        let days = date::parse(&text);
        if let Some(days) = days {
            last.set((text, days));
        }
        or_zero(days)
    }

    #[inline(always)]
    pub fn bool(self) -> (u8, bool) {
        let length = self.end - self.start;
        let word = u64::from_le_bytes(self.load());
        let is_true = (length == 4) & (word as u32 == u32::from_le_bytes(*b"true"));
        let is_false = (length == 5) & (word << 24 == u64::from_le_bytes(*b"\0\0\0false"));
        (u8::from(is_true), is_true | is_false)
    }

    #[inline(always)]
    pub fn text(self, arena: &'a Arena) -> &'a str {
        let text = self.str();
        // An empty field has a separator there.
        if self.load::<1>() == *b"\"" {
            unquoted(text, arena)
        } else {
            text
        }
    }
}

const ASCII_ZEROS: u64 = 0x3030_3030_3030_3030;

#[inline(always)]
fn or_zero(value: Option<i64>) -> (i64, bool) {
    (value.unwrap_or(0), value.is_some())
}

/// The number that eight ASCII digits make, the first one lowest, and whether
/// they are digits.
#[inline(always)]
fn eight_digits(text: u64) -> (i64, bool) {
    let digits = text ^ ASCII_ZEROS;
    let others = (digits | digits.wrapping_add(0x7676_7676_7676_7676)) & 0x8080_8080_8080_8080;
    let pairs = digits.wrapping_mul(10).wrapping_add(digits >> 8) & 0x00ff_00ff_00ff_00ff;
    let fours = pairs.wrapping_mul(100).wrapping_add(pairs >> 16) & 0x0000_ffff_0000_ffff;
    let value = fours.wrapping_mul(10_000).wrapping_add(fours >> 32) & 0xffff_ffff;
    (value as i64, others == 0)
}

/// The text inside quotes that are where they may be.
#[inline(never)]
fn unquoted<'a>(text: &'a str, arena: &'a Arena) -> &'a str {
    let text = &text[1..text.len() - 1];
    if memchr::memchr(b'"', text.as_bytes()).is_none() {
        return text;
    }
    arena.without_doubled_quotes(text)
}

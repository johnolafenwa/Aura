//! The host part of the `time` module.
//!
//! `std/time.au` keeps a `time.DateTime` as Unix seconds, nanoseconds, and an
//! offset in minutes, and does its calendar arithmetic in Aura. The
//! functions here read the clocks and the system time zone, and write and
//! read date and time text.

use super::*;
use std::cell::{Cell, RefCell};

const NANOS_PER_SECOND: i128 = 1_000_000_000;
const SECONDS_PER_DAY: i64 = 86_400;
/// 0001-01-01T00:00:00Z and 9999-12-31T23:59:59Z as Unix seconds.
const MIN_UNIX_SECONDS: i64 = -62_135_596_800;
const MAX_UNIX_SECONDS: i64 = 253_402_300_799;

const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// Appends `value` in at least `width` characters, filled on the left with
/// `fill`.
#[inline(always)]
fn push_number(out: &mut String, value: i64, width: usize, fill: u8) {
    let pairs = crate::native_runtime::DECIMAL_PAIRS;
    // Most fields are two digits: they go in as one pair, with no copy of
    // a length unknown here.
    if width == 2 && (0..100).contains(&value) {
        let pair = value as usize * 2;
        let mut two = [pairs[pair], pairs[pair + 1]];
        if value < 10 {
            two[0] = fill;
        }
        // SAFETY: both bytes are an ASCII digit or the ASCII `fill`.
        out.push_str(unsafe { std::str::from_utf8_unchecked(&two) });
        return;
    }
    if width == 4 && fill == b'0' && (0..10_000).contains(&value) {
        let hi = (value / 100) as usize * 2;
        let lo = (value % 100) as usize * 2;
        let year = [pairs[hi], pairs[hi + 1], pairs[lo], pairs[lo + 1]];
        // SAFETY: both pairs contain only decimal digits.
        out.push_str(unsafe { std::str::from_utf8_unchecked(&year) });
        return;
    }
    push_variable_number(out, value, width, fill);
}

fn push_variable_number(out: &mut String, value: i64, width: usize, fill: u8) {
    if value < 0 {
        // No field of a `DateTime` in range is negative.
        use std::fmt::Write;
        let _ = write!(out, "{value:0width$}");
        return;
    }
    let pairs = crate::native_runtime::DECIMAL_PAIRS;
    let mut digits = [fill; 20];
    let mut at = digits.len();
    let mut rest = value as u64;
    while rest >= 100 {
        let pair = (rest % 100) as usize * 2;
        rest /= 100;
        at -= 2;
        digits[at..at + 2].copy_from_slice(&pairs[pair..pair + 2]);
    }
    if rest >= 10 {
        let pair = rest as usize * 2;
        at -= 2;
        digits[at..at + 2].copy_from_slice(&pairs[pair..pair + 2]);
    } else {
        at -= 1;
        digits[at] = b'0' + rest as u8;
    }
    let start = at.min(digits.len() - width.min(digits.len()));
    // SAFETY: every byte is an ASCII digit or the ASCII `fill`.
    out.push_str(unsafe { std::str::from_utf8_unchecked(&digits[start..]) });
}

fn int(value: i64) -> Value {
    Value::Int(IntegerValue::from_i64(value))
}

fn tuple(element_types: Vec<Type>, elements: Vec<Value>) -> Value {
    Value::Tuple(TupleValue {
        element_types: element_types.into(),
        elements,
    })
}

fn int_arg(args: &[Value], index: usize, name: &str) -> Result<i64> {
    match &args[index] {
        Value::Int(value) => value.as_i128().and_then(|value| i64::try_from(value).ok()),
        _ => None,
    }
    .ok_or_else(|| {
        Diagnostic::coded(
            "AU4001",
            format!("`{name}` expects argument {} to be `int64`", index + 1),
        )
    })
}

/// Days from 1970-01-01 to a proleptic Gregorian date.
pub(crate) fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let shifted_month = if month <= 2 { month + 9 } else { month - 3 };
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The year, month, and day of a count of days from 1970-01-01.
pub(crate) fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let (year, month) = if shifted_month >= 10 {
        (year_of_era + era * 400 + 1, shifted_month - 9)
    } else {
        (year_of_era + era * 400, shifted_month + 3)
    };
    (year, month, day)
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The calendar fields of an instant read at an offset.
struct Fields {
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
    nanos: i64,
    offset_minutes: i64,
    /// 0 for Monday to 6 for Sunday.
    weekday: usize,
    days: i64,
}

#[inline(always)]
fn last_two_digits(value: u32) -> [u8; 2] {
    let n = (value % 100) as usize * 2;
    let pairs = crate::native_runtime::DECIMAL_PAIRS;
    [pairs[n], pairs[n + 1]]
}

#[inline(always)]
fn year_digits(value: u32) -> [u8; 4] {
    let [a, b] = last_two_digits(value / 100);
    let [c, d] = last_two_digits(value);
    [a, b, c, d]
}

impl Fields {
    #[inline]
    fn fixed_width_fields(&self) -> bool {
        (0..10000).contains(&self.year)
            && (0..1_000_000_000).contains(&self.nanos)
            && (-1439..=1439).contains(&self.offset_minutes)
    }

    /// Render short fixed-width directives directly into the inline
    /// string. Long output, variable-width names and invalid patterns
    /// use the general formatter, including its exact diagnostics.
    fn compact_format(&self, pattern: &str) -> Option<Text> {
        use crate::text::INLINE_CAPACITY;
        if pattern.len() > 2 * INLINE_CAPACITY || !self.fixed_width_fields() {
            return None;
        }
        // Each directive below writes at most six bytes.
        let mut buf = [0; INLINE_CAPACITY + 6];
        let mut i = 0;
        let mut chars = pattern.bytes();
        while let Some(b) = chars.next() {
            if i >= INLINE_CAPACITY {
                return None;
            }
            if b != b'%' {
                buf[i] = b;
                i += 1;
                continue;
            }
            let two = match chars.next()? {
                b'Y' => {
                    buf[i..i + 4].copy_from_slice(&year_digits(self.year as u32));
                    i += 4;
                    continue;
                }
                b'y' => last_two_digits(self.year as u32),
                b'm' => last_two_digits(self.month as u32),
                b'd' => last_two_digits(self.day as u32),
                b'H' => last_two_digits(self.hour as u32),
                b'M' => last_two_digits(self.minute as u32),
                b'S' => last_two_digits(self.second as u32),
                b'b' => {
                    buf[i..i + 3].copy_from_slice(&MONTHS[self.month as usize - 1].as_bytes()[..3]);
                    i += 3;
                    continue;
                }
                b'a' => {
                    buf[i..i + 3].copy_from_slice(&WEEKDAYS[self.weekday].as_bytes()[..3]);
                    i += 3;
                    continue;
                }
                flag @ (b'z' | b':') => {
                    let m = self.offset_minutes.unsigned_abs() as u32;
                    buf[i] = if self.offset_minutes < 0 { b'-' } else { b'+' };
                    buf[i + 1..i + 3].copy_from_slice(&last_two_digits(m / 60));
                    i += 3;
                    if flag == b':' {
                        if chars.next() != Some(b'z') {
                            return None;
                        }
                        buf[i] = b':';
                        i += 1;
                    }
                    last_two_digits(m % 60)
                }
                b'%' => {
                    buf[i] = b'%';
                    i += 1;
                    continue;
                }
                _ => return None,
            };
            buf[i..i + 2].copy_from_slice(&two);
            i += 2;
        }
        if i > INLINE_CAPACITY {
            return None;
        }
        // SAFETY: literal UTF-8 bytes were copied unchanged. Each
        // directive starts and ends in ASCII and emits ASCII.
        Some(Text::from_str_with(
            unsafe { std::str::from_utf8_unchecked(&buf[..i]) },
            pattern.is_ascii(),
        ))
    }

    /// Lay out all fixed fields at once. An offset can take the local
    /// year past 9999, in which case the full year needs another digit.
    fn write_rfc3339(&self) -> Text {
        if !self.fixed_width_fields() {
            return self.rfc3339().into();
        }
        let mut buf = *b"0000-00-00T00:00:00.000000000+00:00";
        buf[..4].copy_from_slice(&year_digits(self.year as u32));
        buf[5..7].copy_from_slice(&last_two_digits(self.month as u32));
        buf[8..10].copy_from_slice(&last_two_digits(self.day as u32));
        buf[11..13].copy_from_slice(&last_two_digits(self.hour as u32));
        buf[14..16].copy_from_slice(&last_two_digits(self.minute as u32));
        buf[17..19].copy_from_slice(&last_two_digits(self.second as u32));
        let n = self.nanos as u32;
        let mut end = 19;
        if n != 0 {
            let ms = n / 1_000_000;
            buf[20] = b'0' + (ms / 100) as u8;
            buf[21..23].copy_from_slice(&last_two_digits(ms));
            end = 23;
            if !n.is_multiple_of(1_000_000) {
                let us = n / 1_000;
                buf[23] = b'0' + ((us / 100) % 10) as u8;
                buf[24..26].copy_from_slice(&last_two_digits(us));
                end = 26;
                if !n.is_multiple_of(1_000) {
                    buf[26] = b'0' + ((n / 100) % 10) as u8;
                    buf[27..29].copy_from_slice(&last_two_digits(n));
                    end = 29;
                }
            }
        }
        let offset = self.offset_minutes;
        if offset == 0 {
            buf[end] = b'Z';
            end += 1;
        } else {
            let m = offset.unsigned_abs() as u32;
            let [h1, h2] = last_two_digits(m / 60);
            let [m1, m2] = last_two_digits(m % 60);
            buf[end..end + 6].copy_from_slice(&[
                if offset < 0 { b'-' } else { b'+' },
                h1,
                h2,
                b':',
                m1,
                m2,
            ]);
            end += 6;
        }
        // SAFETY: the template and every byte written into it are ASCII.
        Text::from_str_with(unsafe { std::str::from_utf8_unchecked(&buf[..end]) }, true)
    }
}

impl Fields {
    fn new(unix_seconds: i64, nanos: i64, offset_minutes: i64) -> Self {
        let local = unix_seconds.saturating_add(offset_minutes.saturating_mul(60));
        let days = local.div_euclid(SECONDS_PER_DAY);
        let of_day = local.rem_euclid(SECONDS_PER_DAY);
        let (year, month, day) = civil_from_days(days);
        Self {
            year,
            month,
            day,
            hour: of_day / 3_600,
            minute: of_day % 3_600 / 60,
            second: of_day % 60,
            nanos,
            offset_minutes,
            weekday: (days + 3).rem_euclid(7) as usize,
            days,
        }
    }

    fn push_offset(&self, out: &mut String, colon: bool, zulu: bool) {
        if zulu && self.offset_minutes == 0 {
            out.push('Z');
            return;
        }
        let sign = if self.offset_minutes < 0 { '-' } else { '+' };
        let minutes = self.offset_minutes.abs();
        out.push(sign);
        push_number(out, minutes / 60, 2, b'0');
        if colon {
            out.push(':');
        }
        push_number(out, minutes % 60, 2, b'0');
    }

    fn rfc3339(&self) -> String {
        let mut out = String::with_capacity(35);
        push_number(&mut out, self.year, 4, b'0');
        for (separator, value) in [
            ('-', self.month),
            ('-', self.day),
            ('T', self.hour),
            (':', self.minute),
            (':', self.second),
        ] {
            out.push(separator);
            push_number(&mut out, value, 2, b'0');
        }
        if self.nanos != 0 {
            out.push('.');
            if self.nanos % 1_000_000 == 0 {
                push_number(&mut out, self.nanos / 1_000_000, 3, b'0');
            } else if self.nanos % 1_000 == 0 {
                push_number(&mut out, self.nanos / 1_000, 6, b'0');
            } else {
                push_number(&mut out, self.nanos, 9, b'0');
            }
        }
        self.push_offset(&mut out, true, true);
        out
    }

    fn format(&self, pattern: &str) -> std::result::Result<String, String> {
        if crate::builtin_limit::active() {
            // A directive produces at most a nanosecond field or a month name.
            let bound = (pattern.len() as u64).saturating_add(
                (pattern.bytes().filter(|b| *b == b'%').count() as u64).saturating_mul(12),
            );
            if !crate::builtin_limit::fits(bound) {
                return Err("formatted date exceeds the output allowance".to_string());
            }
        }
        let mut out = String::with_capacity(pattern.len() + 16);
        let mut chars = pattern.chars();
        while let Some(ch) = chars.next() {
            if ch != '%' {
                out.push(ch);
                continue;
            }
            let Some(directive) = chars.next() else {
                return Err("the pattern ends with a lone `%`".to_string());
            };
            match directive {
                'Y' => push_number(&mut out, self.year, 4, b'0'),
                'y' => push_number(&mut out, self.year % 100, 2, b'0'),
                'm' => push_number(&mut out, self.month, 2, b'0'),
                'd' => push_number(&mut out, self.day, 2, b'0'),
                'e' => push_number(&mut out, self.day, 2, b' '),
                'H' => push_number(&mut out, self.hour, 2, b'0'),
                'I' => push_number(&mut out, (self.hour + 11) % 12 + 1, 2, b'0'),
                'p' => out.push_str(if self.hour < 12 { "AM" } else { "PM" }),
                'M' => push_number(&mut out, self.minute, 2, b'0'),
                'S' => push_number(&mut out, self.second, 2, b'0'),
                'f' => push_number(&mut out, self.nanos / 1_000, 6, b'0'),
                'j' => {
                    let ordinal = self.days - days_from_civil(self.year, 1, 1) + 1;
                    push_number(&mut out, ordinal, 3, b'0');
                }
                'a' => out.push_str(&WEEKDAYS[self.weekday][..3]),
                'A' => out.push_str(WEEKDAYS[self.weekday]),
                'b' => out.push_str(&MONTHS[self.month as usize - 1][..3]),
                'B' => out.push_str(MONTHS[self.month as usize - 1]),
                'z' => self.push_offset(&mut out, false, false),
                ':' => {
                    if chars.next() != Some('z') {
                        return Err("`%:` must be followed by `z`".to_string());
                    }
                    self.push_offset(&mut out, true, false);
                }
                '%' => out.push('%'),
                other => return Err(format!("unknown directive `%{other}`")),
            }
        }
        Ok(out)
    }
}

#[inline]
fn decimal_pair([a, b]: [u8; 2]) -> Option<i64> {
    let a = a.wrapping_sub(b'0');
    let b = b.wrapping_sub(b'0');
    (a < 10 && b < 10).then(|| i64::from(10 * a + b))
}

/// A cursor over the text being parsed.
struct Reader<'a> {
    rest: &'a str,
}

impl<'a> Reader<'a> {
    /// Reads from `min` to `max` ASCII digits as a number.
    #[inline]
    fn digits(&mut self, min: usize, max: usize, what: &str) -> std::result::Result<i64, String> {
        let bytes = self.rest.as_bytes();
        // A successful pair also establishes a UTF-8 boundary. Only
        // advance after checking the entire field. Variable-width dates
        // still accept one digit if the second byte is a separator.
        if max == 2 && min <= 2 {
            if let Some(value) = bytes.first_chunk().copied().and_then(decimal_pair) {
                self.rest = &self.rest[2..];
                return Ok(value);
            }
        } else if min == 4 && max == 4 {
            if let Some(&[a, b, c, d]) = bytes.first_chunk() {
                if let (Some(hi), Some(lo)) = (decimal_pair([a, b]), decimal_pair([c, d])) {
                    self.rest = &self.rest[4..];
                    return Ok(hi * 100 + lo);
                }
            }
            return Err(self.expected(what));
        }
        self.variable_digits(min, max, what)
    }

    fn variable_digits(
        &mut self,
        min: usize,
        max: usize,
        what: &str,
    ) -> std::result::Result<i64, String> {
        let bytes = self.rest.as_bytes();
        let mut count = 0;
        let mut value = 0_i64;
        while count < max && count < bytes.len() && bytes[count].is_ascii_digit() {
            value = value * 10 + i64::from(bytes[count] - b'0');
            count += 1;
        }
        if count < min {
            return Err(self.expected(what));
        }
        self.rest = &self.rest[count..];
        Ok(value)
    }

    /// The error of a read that found something other than `what`, out of
    /// line so the reads that succeed save nothing for it.
    #[cold]
    #[inline(never)]
    fn expected(&self, what: &str) -> String {
        format!("expected {what} at `{}`", self.preview())
    }

    /// [`Self::expected`] of the character `expected`.
    #[cold]
    #[inline(never)]
    fn expected_literal(&self, expected: char) -> String {
        format!("expected `{expected}` at `{}`", self.preview())
    }

    fn preview(&self) -> String {
        self.rest.chars().take(12).collect()
    }

    fn literal(&mut self, expected: char) -> std::result::Result<(), String> {
        match self.rest.strip_prefix(expected) {
            Some(rest) => {
                self.rest = rest;
                Ok(())
            }
            None => Err(self.expected_literal(expected)),
        }
    }

    /// Reads one of `names`, in full or as its first three letters,
    /// ignoring ASCII case, and returns its index.
    fn name(
        &mut self,
        names: &[&str],
        short: bool,
        what: &str,
    ) -> std::result::Result<usize, String> {
        if short {
            if let Some(prefix) = self.rest.as_bytes().first_chunk::<3>() {
                // All short names start with three ASCII letters.
                for (index, name) in names.iter().enumerate() {
                    if prefix.eq_ignore_ascii_case(&name.as_bytes()[..3]) {
                        self.rest = &self.rest[3..];
                        return Ok(index);
                    }
                }
            }
        } else {
            for (index, name) in names.iter().enumerate() {
                if self
                    .rest
                    .get(..name.len())
                    .is_some_and(|s| s.eq_ignore_ascii_case(name))
                {
                    self.rest = &self.rest[name.len()..];
                    return Ok(index);
                }
            }
        }
        Err(self.expected(what))
    }

    /// Reads a fraction of a second of one to nine digits as nanoseconds.
    fn fraction(&mut self) -> std::result::Result<i64, String> {
        let before = self.rest.len();
        let value = self.digits(1, 9, "a fraction of a second")?;
        let digits = before - self.rest.len();
        Ok(value * 10_i64.pow(9 - digits as u32))
    }

    /// Reads `+hh:mm`, `+hhmm`, or `Z` as minutes east of UTC.
    fn offset(&mut self, allow_zulu: bool) -> std::result::Result<i64, String> {
        if allow_zulu {
            if let Some(rest) = self
                .rest
                .strip_prefix('Z')
                .or_else(|| self.rest.strip_prefix('z'))
            {
                self.rest = rest;
                return Ok(0);
            }
        }
        let sign = if self.rest.starts_with('+') {
            1
        } else if self.rest.starts_with('-') {
            -1
        } else {
            return Err(format!("expected a UTC offset at `{}`", self.preview()));
        };
        self.rest = &self.rest[1..];
        let hours = self.digits(2, 2, "two offset hour digits")?;
        if let Some(rest) = self.rest.strip_prefix(':') {
            self.rest = rest;
        }
        let minutes = self.digits(2, 2, "two offset minute digits")?;
        if hours > 23 || minutes > 59 {
            return Err(format!("offset {hours:02}:{minutes:02} is out of range"));
        }
        Ok(sign * (hours * 60 + minutes))
    }
}

/// The fields a parse collected, before they are checked together.
#[derive(Default)]
struct Parsed {
    year: Option<i64>,
    month: Option<i64>,
    day: Option<i64>,
    hour: Option<i64>,
    hour12: Option<i64>,
    afternoon: Option<bool>,
    minute: Option<i64>,
    second: Option<i64>,
    nanos: i64,
    offset_minutes: i64,
}

impl Parsed {
    /// The instant the fields name: Unix seconds, nanoseconds, and offset.
    fn finish(self) -> std::result::Result<(i64, i64, i64), String> {
        let year = self.year.ok_or("the pattern reads no year")?;
        let month = self.month.unwrap_or(1);
        let day = self.day.unwrap_or(1);
        let hour = match (self.hour, self.hour12) {
            (Some(hour), _) => hour,
            (None, Some(hour12)) => {
                if !(1..=12).contains(&hour12) {
                    return Err(format!("hour {hour12} is outside 1 to 12"));
                }
                hour12 % 12 + if self.afternoon == Some(true) { 12 } else { 0 }
            }
            (None, None) => 0,
        };
        let minute = self.minute.unwrap_or(0);
        let second = self.second.unwrap_or(0);
        if !(1..=9999).contains(&year) {
            return Err(format!("year {year} is outside 1 to 9999"));
        }
        if !(1..=12).contains(&month) {
            return Err(format!("month {month} is outside 1 to 12"));
        }
        if day < 1 || day > days_in_month(year, month) {
            return Err(format!("day {day} is not in month {month} of {year}"));
        }
        if hour > 23 {
            return Err(format!("hour {hour} is outside 0 to 23"));
        }
        if minute > 59 {
            return Err(format!("minute {minute} is outside 0 to 59"));
        }
        if second > 59 {
            return Err(format!("second {second} is outside 0 to 59"));
        }
        let seconds = days_from_civil(year, month, day) * SECONDS_PER_DAY
            + hour * 3_600
            + minute * 60
            + second
            - self.offset_minutes * 60;
        if !(MIN_UNIX_SECONDS..=MAX_UNIX_SECONDS).contains(&seconds) {
            return Err("the year is outside 1 to 9999".to_string());
        }
        Ok((seconds, self.nanos, self.offset_minutes))
    }
}

/// The fixed-width part of an RFC 3339 time. A successful read also
/// establishes the UTF-8 boundary after the seconds. On failure the
/// field reader diagnoses the first error at the original position.
fn rfc3339_prefix(text: &str) -> Option<Parsed> {
    let b = text.as_bytes().first_chunk::<19>()?;
    if b[4] != b'-'
        || b[7] != b'-'
        || !matches!(b[10], b'T' | b't' | b' ')
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let pair = |at: usize| decimal_pair([b[at], b[at + 1]]);
    Some(Parsed {
        year: Some(pair(0)? * 100 + pair(2)?),
        month: Some(pair(5)?),
        day: Some(pair(8)?),
        hour: Some(pair(11)?),
        minute: Some(pair(14)?),
        second: Some(pair(17)?),
        ..Parsed::default()
    })
}

#[cold]
fn read_rfc3339_fields(reader: &mut Reader<'_>) -> std::result::Result<Parsed, String> {
    let mut parsed = Parsed {
        year: Some(reader.digits(4, 4, "four year digits")?),
        ..Parsed::default()
    };
    reader.literal('-')?;
    parsed.month = Some(reader.digits(2, 2, "two month digits")?);
    reader.literal('-')?;
    parsed.day = Some(reader.digits(2, 2, "two day digits")?);
    match reader.rest.chars().next() {
        Some('T' | 't' | ' ') => reader.rest = &reader.rest[1..],
        _ => return Err(format!("expected `T` at `{}`", reader.preview())),
    }
    parsed.hour = Some(reader.digits(2, 2, "two hour digits")?);
    reader.literal(':')?;
    parsed.minute = Some(reader.digits(2, 2, "two minute digits")?);
    reader.literal(':')?;
    parsed.second = Some(reader.digits(2, 2, "two second digits")?);
    Ok(parsed)
}

fn parse_rfc3339(text: &str) -> std::result::Result<(i64, i64, i64), String> {
    let mut reader = Reader { rest: text };
    let mut parsed = if let Some(parsed) = rfc3339_prefix(text) {
        reader.rest = &text[19..];
        parsed
    } else {
        read_rfc3339_fields(&mut reader)?
    };
    if let Some(rest) = reader.rest.strip_prefix('.') {
        reader.rest = rest;
        parsed.nanos = reader.fraction()?;
        // Digits past the ninth are below a nanosecond and are dropped.
        reader.rest = reader
            .rest
            .trim_start_matches(|ch: char| ch.is_ascii_digit());
    }
    parsed.offset_minutes = reader.offset(true)?;
    if !reader.rest.is_empty() {
        return Err(format!("unexpected text `{}` at the end", reader.preview()));
    }
    parsed.finish()
}

fn parse_with_pattern(text: &str, pattern: &str) -> std::result::Result<(i64, i64, i64), String> {
    let mut reader = Reader { rest: text };
    let mut parsed = Parsed::default();
    let mut chars = pattern.chars();
    while let Some(ch) = chars.next() {
        if ch != '%' {
            if ch.is_whitespace() {
                reader.rest = reader.rest.trim_start();
            } else {
                reader.literal(ch)?;
            }
            continue;
        }
        let Some(directive) = chars.next() else {
            return Err("the pattern ends with a lone `%`".to_string());
        };
        match directive {
            'Y' => parsed.year = Some(reader.digits(4, 4, "four year digits")?),
            'y' => {
                // As POSIX reads two digits: 69 to 99 are the 1900s.
                let short = reader.digits(2, 2, "two year digits")?;
                parsed.year = Some(if short >= 69 {
                    1900 + short
                } else {
                    2000 + short
                });
            }
            'm' => parsed.month = Some(reader.digits(1, 2, "a month")?),
            'd' => parsed.day = Some(reader.digits(1, 2, "a day")?),
            'e' => {
                reader.rest = reader.rest.trim_start();
                parsed.day = Some(reader.digits(1, 2, "a day")?);
            }
            'H' => parsed.hour = Some(reader.digits(1, 2, "an hour")?),
            'I' => parsed.hour12 = Some(reader.digits(1, 2, "an hour")?),
            'p' => parsed.afternoon = Some(reader.name(&["AM", "PM"], false, "AM or PM")? == 1),
            'M' => parsed.minute = Some(reader.digits(1, 2, "a minute")?),
            'S' => parsed.second = Some(reader.digits(1, 2, "a second")?),
            'f' => parsed.nanos = reader.fraction()?,
            'a' => {
                reader.name(&WEEKDAYS, true, "a weekday name")?;
            }
            'A' => {
                reader.name(&WEEKDAYS, false, "a weekday name")?;
            }
            'b' => parsed.month = Some(reader.name(&MONTHS, true, "a month name")? as i64 + 1),
            'B' => parsed.month = Some(reader.name(&MONTHS, false, "a month name")? as i64 + 1),
            'z' => parsed.offset_minutes = reader.offset(true)?,
            ':' => {
                if chars.next() != Some('z') {
                    return Err("`%:` must be followed by `z`".to_string());
                }
                parsed.offset_minutes = reader.offset(true)?;
            }
            '%' => reader.literal('%')?,
            'j' => return Err("`%j` cannot be parsed".to_string()),
            other => return Err(format!("unknown directive `%{other}`")),
        }
    }
    if !reader.rest.is_empty() {
        return Err(format!("unexpected text `{}` at the end", reader.preview()));
    }
    parsed.finish()
}

/// What the last format or parse on this thread came to. `std/time.au`
/// reads it in the statements that follow the call. No task can be
/// suspended between them, so a task never reads another task's outcome.
struct Outcome {
    failed: Cell<bool>,
    seconds: Cell<i64>,
    nanos: Cell<i64>,
    offset: Cell<i64>,
    message: RefCell<String>,
}

thread_local! {
    static OUTCOME: Outcome = const {
        Outcome {
            failed: Cell::new(false),
            seconds: Cell::new(0),
            nanos: Cell::new(0),
            offset: Cell::new(0),
            message: RefCell::new(String::new()),
        }
    };
}

fn keep_failure(outcome: &Outcome, message: String) {
    outcome.failed.set(true);
    *outcome.message.borrow_mut() = message;
}

/// The text of an instant written as `pattern` directs. A pattern that
/// cannot be followed gives an empty text and a kept failure.
pub(crate) fn format_text(
    unix_seconds: i64,
    nanos: i64,
    offset_minutes: i64,
    pattern: &str,
) -> Text {
    let fields = Fields::new(unix_seconds, nanos, offset_minutes);
    // Keep the same conservative size check under an output allowance.
    let short = if crate::builtin_limit::active() {
        None
    } else {
        fields.compact_format(pattern)
    };
    let formatted = match short {
        Some(text) => Ok(text),
        None => fields.format(pattern).map(Text::from),
    };
    OUTCOME.with(|outcome| match formatted {
        Ok(text) => {
            outcome.failed.set(false);
            text
        }
        Err(message) => {
            keep_failure(outcome, message);
            Text::new()
        }
    })
}

/// Parses `text` as RFC 3339, or as `pattern` directs, and keeps the
/// instant or the failure. Whether it parsed.
pub(crate) fn parse_text(text: &str, pattern: Option<&str>) -> bool {
    let parsed = match pattern {
        Some(pattern) => parse_with_pattern(text, pattern),
        None => parse_rfc3339(text),
    };
    OUTCOME.with(|outcome| match parsed {
        Ok((seconds, nanos, offset)) => {
            outcome.failed.set(false);
            outcome.seconds.set(seconds);
            outcome.nanos.set(nanos);
            outcome.offset.set(offset);
            true
        }
        Err(message) => {
            keep_failure(outcome, message);
            false
        }
    })
}

/// Whether the last format or parse on this thread failed.
pub(crate) fn outcome_failed() -> bool {
    OUTCOME.with(|outcome| outcome.failed.get())
}

/// Why the last format or parse on this thread failed.
pub(crate) fn outcome_message() -> String {
    OUTCOME.with(|outcome| outcome.message.borrow().clone())
}

/// Part `index` of the last instant parsed on this thread: 0 for its Unix
/// seconds, 1 for its nanoseconds, 2 for its offset in minutes.
pub(crate) fn parsed_part(index: usize) -> i64 {
    OUTCOME.with(|outcome| match index {
        0 => outcome.seconds.get(),
        1 => outcome.nanos.get(),
        _ => outcome.offset.get(),
    })
}

/// The whole seconds of a Duration, rounded down.
pub(crate) fn duration_seconds(nanos: i128) -> i64 {
    nanos
        .div_euclid(NANOS_PER_SECOND)
        .clamp(i128::from(i64::MIN / 4), i128::from(i64::MAX / 4)) as i64
}

/// The nanoseconds of a Duration past its whole seconds.
pub(crate) fn duration_nanos(nanos: i128) -> i64 {
    nanos.rem_euclid(NANOS_PER_SECOND) as i64
}

/// The Duration of `seconds` and `nanos`.
pub(crate) fn duration_of(seconds: i64, nanos: i64) -> i128 {
    i128::from(seconds) * NANOS_PER_SECOND + i128::from(nanos)
}

/// Minutes east of UTC that the system time zone has at `unix_seconds`.
pub(crate) fn local_offset_minutes(unix_seconds: i64) -> i64 {
    #[cfg(unix)]
    {
        // Every instant a `DateTime` holds fits a 64-bit `time_t`.
        // The `libc` crate marks the musl `time_t` deprecated ahead of a
        // change of its width, which this cast follows.
        #[allow(deprecated)]
        let instant = unix_seconds as libc::time_t;
        // SAFETY: `localtime_r` writes only the `tm` it is given and reads
        // the time zone database under libc's own lock.
        let seconds = unsafe {
            let mut fields: libc::tm = std::mem::zeroed();
            if libc::localtime_r(&instant, &mut fields).is_null() {
                return 0;
            }
            fields.tm_gmtoff as i64
        };
        // Offsets with seconds, used before standard time, round down.
        seconds.div_euclid(60).clamp(-1_439, 1_439)
    }
    #[cfg(not(unix))]
    {
        let _ = unix_seconds;
        0
    }
}

/// `time::__aura_now`: Unix seconds and nanoseconds from the system clock.
pub fn host_time_now(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    host_expect_arity("time::__aura_now", &args, 0)?;
    let (seconds, nanos) = match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
    {
        Ok(since) => (since.as_secs() as i64, i64::from(since.subsec_nanos())),
        // A clock set before 1970 reads as the epoch.
        Err(_) => (0, 0),
    };
    let int64 = || Type::named("int64");
    Ok(tuple(
        vec![int64(), int64()],
        vec![int(seconds.min(MAX_UNIX_SECONDS)), int(nanos)],
    ))
}

/// `time::__aura_monotonic`: time since the first reading in this process,
/// plus one hour so that a reading is never zero.
pub fn host_time_monotonic(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    host_expect_arity("time::__aura_monotonic", &args, 0)?;
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let elapsed = START.get_or_init(std::time::Instant::now).elapsed();
    Ok(Value::Duration(
        elapsed.as_nanos() as i128 + 3_600 * NANOS_PER_SECOND,
    ))
}

/// `time::__aura_local_offset_minutes`.
pub fn host_time_local_offset_minutes(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "time::__aura_local_offset_minutes";
    host_expect_arity(name, &args, 1)?;
    Ok(int(local_offset_minutes(int_arg(&args, 0, name)?)))
}

fn duration_arg(args: &[Value], name: &str) -> Result<i128> {
    host_expect_arity(name, args, 1)?;
    match &args[0] {
        Value::Duration(nanos) => Ok(*nanos),
        _ => Err(Diagnostic::coded(
            "AU4001",
            format!("`{name}` expects a `Duration`"),
        )),
    }
}

/// `time::__aura_duration_seconds`: the whole seconds of a Duration, rounded
/// down.
pub fn host_time_duration_seconds(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    duration_arg(&args, "time::__aura_duration_seconds").map(|nanos| int(duration_seconds(nanos)))
}

/// `time::__aura_duration_nanos`: the nanoseconds of a Duration past its
/// whole seconds.
pub fn host_time_duration_nanos(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    duration_arg(&args, "time::__aura_duration_nanos").map(|nanos| int(duration_nanos(nanos)))
}

/// `time::__aura_duration`: the Duration of `seconds` and `nanos`.
pub fn host_time_duration(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "time::__aura_duration";
    host_expect_arity(name, &args, 2)?;
    Ok(Value::Duration(duration_of(
        int_arg(&args, 0, name)?,
        int_arg(&args, 1, name)?,
    )))
}

/// The RFC 3339 text of an instant read at `offset_minutes`.
pub(crate) fn rfc3339_text(unix_seconds: i64, nanos: i64, offset_minutes: i64) -> Text {
    Fields::new(unix_seconds, nanos, offset_minutes).write_rfc3339()
}

/// `time::__aura_rfc3339`.
pub fn host_time_rfc3339(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "time::__aura_rfc3339";
    host_expect_arity(name, &args, 3)?;
    Ok(Value::string(rfc3339_text(
        int_arg(&args, 0, name)?,
        int_arg(&args, 1, name)?,
        int_arg(&args, 2, name)?,
    )))
}

/// `time::__aura_format`: the text, or an empty text and a kept failure
/// for a pattern that cannot be followed.
pub fn host_time_format(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "time::__aura_format";
    host_expect_arity(name, &args, 4)?;
    Ok(Value::string(format_text(
        int_arg(&args, 0, name)?,
        int_arg(&args, 1, name)?,
        int_arg(&args, 2, name)?,
        host_string_ref_arg(&args, 3, name)?,
    )))
}

/// `time::__aura_parse_rfc3339`: whether the text parsed. The instant or
/// the failure is kept.
pub fn host_time_parse_rfc3339(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "time::__aura_parse_rfc3339";
    host_expect_arity(name, &args, 1)?;
    Ok(Value::Bool(parse_text(
        host_string_ref_arg(&args, 0, name)?,
        None,
    )))
}

/// `time::__aura_parse`: whether the text parsed. The instant or the
/// failure is kept.
pub fn host_time_parse(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "time::__aura_parse";
    host_expect_arity(name, &args, 2)?;
    Ok(Value::Bool(parse_text(
        host_string_ref_arg(&args, 0, name)?,
        Some(host_string_ref_arg(&args, 1, name)?),
    )))
}

/// `time::__aura_failed`: whether the last format or parse failed.
pub fn host_time_failed(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    host_expect_arity("time::__aura_failed", &args, 0)?;
    Ok(Value::Bool(outcome_failed()))
}

/// `time::__aura_error`: why the last format or parse failed.
pub fn host_time_error(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    host_expect_arity("time::__aura_error", &args, 0)?;
    Ok(Value::string(outcome_message()))
}

/// `time::__aura_parsed_seconds`: the Unix seconds of the last parse.
pub fn host_time_parsed_seconds(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    host_expect_arity("time::__aura_parsed_seconds", &args, 0)?;
    Ok(int(parsed_part(0)))
}

/// `time::__aura_parsed_nanos`: the nanoseconds of the last parse.
pub fn host_time_parsed_nanos(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    host_expect_arity("time::__aura_parsed_nanos", &args, 0)?;
    Ok(int(parsed_part(1)))
}

/// `time::__aura_parsed_offset`: the offset in minutes of the last parse.
pub fn host_time_parsed_offset(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    host_expect_arity("time::__aura_parsed_offset", &args, 0)?;
    Ok(int(parsed_part(2)))
}

/// The interpreter's entry for a `time` host builtin.
pub fn time_host_function(name: &str) -> Option<host_builtins::HostBuiltinFn> {
    Some(match name {
        "time::__aura_now" => host_time_now,
        "time::__aura_monotonic" => host_time_monotonic,
        "time::__aura_local_offset_minutes" => host_time_local_offset_minutes,
        "time::__aura_duration_seconds" => host_time_duration_seconds,
        "time::__aura_duration_nanos" => host_time_duration_nanos,
        "time::__aura_duration" => host_time_duration,
        "time::__aura_rfc3339" => host_time_rfc3339,
        "time::__aura_format" => host_time_format,
        "time::__aura_parse_rfc3339" => host_time_parse_rfc3339,
        "time::__aura_parse" => host_time_parse,
        "time::__aura_failed" => host_time_failed,
        "time::__aura_error" => host_time_error,
        "time::__aura_parsed_seconds" => host_time_parsed_seconds,
        "time::__aura_parsed_nanos" => host_time_parsed_nanos,
        "time::__aura_parsed_offset" => host_time_parsed_offset,
        _ => return None,
    })
}

#[cfg(test)]
#[path = "time_host_tests.rs"]
mod tests;

//! Times as seconds since 1970-01-01T00:00:00, in the Gregorian calendar.

use crate::value::pair;
use std::cell::Cell;

pub const MINUTE: i64 = 60;
pub const HOUR: i64 = 60 * MINUTE;
pub const DAY: i64 = 24 * HOUR;

const fn is_leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

const fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The days from 1970-01-01 to a date. The year starts in March here, so the
/// leap day is its last day.
const fn days_from_date(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn date_from_days(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    (era * 400 + year_of_era + i64::from(month <= 2), month, day)
}

/// The digits of `text` as a number, when there are no other characters.
fn digits(text: &[u8]) -> Option<i64> {
    text.iter().try_fold(0, |number, byte| {
        byte.is_ascii_digit()
            .then(|| number * 10 + i64::from(byte - b'0'))
    })
}

/// Reads `YYYY-MM-DD` with a year from 1970 to 2099.
pub fn parse_date(text: &[u8]) -> Option<i64> {
    if text.len() != 10 || text[4] != b'-' || text[7] != b'-' {
        return None;
    }
    let (year, month, day) = (
        digits(&text[..4])?,
        digits(&text[5..7])?,
        digits(&text[8..])?,
    );
    let valid = (1970..=2099).contains(&year)
        && (1..=12).contains(&month)
        && (1..=days_in_month(year, month)).contains(&day);
    valid.then(|| days_from_date(year, month, day) * DAY)
}

/// The days before each month from January 1970 to December 2099, and the days of the
/// month.
static MONTHS: [(u16, u8); 1560] = {
    let mut months = [(0, 0); 1560];
    let mut place = 0;
    while place < 1560 {
        let (year, month) = (1970 + place as i64 / 12, place as i64 % 12 + 1);
        let days = days_in_month(year, month);
        months[place] = (days_from_date(year, month, 1) as u16, days as u8);
        place += 1;
    }
    months
};

/// Reads `YYYY-MM-DDTHH:MM:SS`.
pub fn parse_time(text: &[u8]) -> Option<i64> {
    let text: &[u8; 19] = text.try_into().ok()?;
    let marks = [text[4], text[7], text[10], text[13], text[16]];
    let mut largest = 0;
    let mut digits = |at: usize| {
        let (high, low) = (text[at].wrapping_sub(b'0'), text[at + 1].wrapping_sub(b'0'));
        largest = largest.max(high).max(low);
        u32::from(high) * 10 + u32::from(low)
    };
    let (century, year, month, day) = (digits(0), digits(2), digits(5), digits(8));
    let (hour, minute, second) = (digits(11), digits(14), digits(17));
    let good = marks == *b"--T::"
        && largest < 10
        && (1..=12).contains(&month)
        && hour < 24
        && minute < 60
        && second < 60;
    let place = (century * 1200 + year * 12 + month).wrapping_sub(1970 * 12 + 1);
    let &(start, days) = MONTHS.get(place as usize)?;
    let good = good && (1..=u32::from(days)).contains(&day);
    let days = i64::from(start) + i64::from(day) - 1;
    good.then(|| days * DAY + i64::from(hour * 3600 + minute * 60 + second))
}

thread_local! {
    /// The day that was written last, and its text with a `T` behind it.
    static LAST_DAY: Cell<(i64, [u8; 11])> = const { Cell::new((0, *b"1970-01-01T")) };
}

/// The text of a day with a year of at most four digits.
fn day_text(days: i64) -> [u8; 11] {
    let last = LAST_DAY.get();
    if last.0 == days {
        return last.1;
    }
    let (year, month, day) = date_from_days(days);
    let mut text = *b"0000-00-00T";
    text[..2].copy_from_slice(&pair(year as usize / 100));
    text[2..4].copy_from_slice(&pair(year as usize % 100));
    text[5..7].copy_from_slice(&pair(month as usize));
    text[8..10].copy_from_slice(&pair(day as usize));
    LAST_DAY.set((days, text));
    text
}

pub fn write_time(out: &mut Vec<u8>, time: i64) {
    let days = time.div_euclid(DAY);
    if !(0..2_932_897).contains(&days) {
        return write_far_time(out, time);
    }
    let second = time.rem_euclid(DAY) as usize;
    let two = |number: usize| u64::from(u16::from_le_bytes(pair(number)));
    let colon = u64::from(b':');
    let clock = two(second / 3600)
        | colon << 16
        | two(second / 60 % 60) << 24
        | colon << 40
        | two(second % 60) << 48;
    out.reserve(19);
    out.extend_from_slice(&day_text(days));
    out.extend_from_slice(&clock.to_le_bytes());
}

/// Writes a time whose year does not have four digits.
#[cold]
fn write_far_time(out: &mut Vec<u8>, time: i64) {
    let (year, month, day) = date_from_days(time.div_euclid(DAY));
    let second = time.rem_euclid(DAY);
    let text = format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}",
        second / HOUR,
        second / MINUTE % 60,
        second % 60
    );
    out.extend_from_slice(text.as_bytes());
}

pub fn time_text(time: i64) -> String {
    let mut out = Vec::new();
    write_time(&mut out, time);
    String::from_utf8(out).expect("a time is ASCII")
}

/// A time, or `-` when there is none or it is before 1970.
pub fn time_or_dash(time: Option<i64>) -> String {
    match time {
        Some(time) if time >= 0 => time_text(time),
        _ => "-".to_string(),
    }
}

pub fn hour(time: i64) -> i64 {
    time.rem_euclid(DAY) / HOUR
}

/// The day of the week, 0 for Monday. 1970-01-01 was a Thursday.
pub fn weekday(time: i64) -> i64 {
    (time.div_euclid(DAY) + 3).rem_euclid(7)
}

//! Times as seconds since 1970-01-01T00:00:00, in the Gregorian calendar.

use std::io::Write;

pub const MINUTE: i64 = 60;
pub const HOUR: i64 = 60 * MINUTE;
pub const DAY: i64 = 24 * HOUR;

fn is_leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The days from 1970-01-01 to a date. The year starts in March here, so the
/// leap day is its last day.
fn days_from_date(year: i64, month: i64, day: i64) -> i64 {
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

/// Reads `YYYY-MM-DDTHH:MM:SS`.
pub fn parse_time(text: &[u8]) -> Option<i64> {
    if text.len() != 19 || text[10] != b'T' || text[13] != b':' || text[16] != b':' {
        return None;
    }
    let date = parse_date(&text[..10])?;
    let (hour, minute, second) = (
        digits(&text[11..13])?,
        digits(&text[14..16])?,
        digits(&text[17..])?,
    );
    let valid = hour < 24 && minute < 60 && second < 60;
    valid.then(|| date + hour * HOUR + minute * MINUTE + second)
}

pub fn write_time(out: &mut Vec<u8>, time: i64) {
    let (year, month, day) = date_from_days(time.div_euclid(DAY));
    let second = time.rem_euclid(DAY);
    write!(
        out,
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}",
        second / HOUR,
        second / MINUTE % 60,
        second % 60
    )
    .expect("writing to memory");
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

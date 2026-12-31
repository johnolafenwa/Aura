//! Gregorian dates as days since 1970-01-01, for the years 0001 to 9999.

use crate::simd::simd_fn;

pub const FIRST_DAY: i64 = -719_162; // 0001-01-01
pub const LAST_DAY: i64 = 2_932_896; // 9999-12-31

simd_fn! {
    pub fn all_in_range(days: &[i64]) -> bool {
        days.iter().fold(true, |all, day| all & (*day >= FIRST_DAY) & (*day <= LAST_DAY))
    }
}

pub fn is_leap(year: i64) -> bool {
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

/// Days since the epoch. Years are counted from March, so that the leap day
/// comes last.
pub fn from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let year_of_era = y.rem_euclid(400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The year, month and day of a day number in range, by the multiplications of
/// Neri and Schneider. Other numbers give some date.
#[inline(always)]
pub fn to_civil(days: i64) -> (i64, i64, i64) {
    let n1 = (days as u32)
        .wrapping_add(719_468)
        .wrapping_mul(4)
        .wrapping_add(3);
    let century = n1 / 146_097;
    let n2 = n1 % 146_097 | 3;
    let product = 2_939_745 * u64::from(n2);
    let year_of_century = (product >> 32) as u32;
    let day_of_year = product as u32 / 2_939_745 / 4;
    let n3 = 2_141 * day_of_year + 197_913;
    let after_december = u32::from(day_of_year >= 306);
    let year = 100 * century + year_of_century + after_december;
    let month = (n3 >> 16) - 12 * after_december;
    let day = (n3 & 0xffff) / 2_141 + 1;
    (i64::from(year), i64::from(month), i64::from(day))
}

/// 0 for Monday.
#[inline(always)]
pub fn weekday(days: i64) -> i64 {
    // The offset is a multiple of 7 that makes every date positive.
    i64::from((days as u32).wrapping_add(719_166 + 3) % 7)
}

#[inline(always)]
pub fn month_start(days: i64) -> i64 {
    let (_, _, day) = to_civil(days);
    days - day + 1
}

/// Parses exactly `YYYY-MM-DD`, if that date exists.
pub fn parse(text: &[u8]) -> Option<i64> {
    if text.len() != 10 || text[4] != b'-' || text[7] != b'-' {
        return None;
    }
    // One subtraction gives all digits, and shows at once what is not one.
    let digits = u64::from_le_bytes([
        text[0], text[1], text[2], text[3], text[5], text[6], text[8], text[9],
    ])
    .wrapping_sub(0x3030_3030_3030_3030);
    let too_large = digits.wrapping_add(0x7676_7676_7676_7676);
    if (digits | too_large) & 0x8080_8080_8080_8080 != 0 {
        return None;
    }
    // Pairs of digits, then the two pairs of the year.
    let pairs = digits.wrapping_mul(10).wrapping_add(digits >> 8) & 0x00ff_00ff_00ff_00ff;
    let year = (pairs & 0xff) * 100 + (pairs >> 16 & 0xff);
    let (year, month, day) = (
        year as i64,
        (pairs >> 32 & 0xff) as i64,
        (pairs >> 48) as i64,
    );
    let exists =
        year >= 1 && (1..=12).contains(&month) && (1..=days_in_month(year, month)).contains(&day);
    exists.then(|| from_civil(year, month, day))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_day() {
        let mut expected = (1, 1, 1);
        for days in FIRST_DAY..=LAST_DAY {
            let (year, month, day) = to_civil(days);
            assert_eq!((year, month, day), expected);
            assert_eq!(from_civil(year, month, day), days);
            assert_eq!(weekday(days), (days + 3).rem_euclid(7));
            let text = format!("{year:04}-{month:02}-{day:02}");
            assert_eq!(parse(text.as_bytes()), Some(days));
            expected = if day < days_in_month(year, month) {
                (year, month, day + 1)
            } else if month < 12 {
                (year, month + 1, 1)
            } else {
                (year + 1, 1, 1)
            };
        }
    }

    #[test]
    fn bad_dates() {
        for text in [
            "2023-02-29",
            "0000-01-01",
            "2023-13-01",
            "2023-00-10",
            "2023-1a-01",
            "2023/01/01",
            "2023-01-00",
            "202:-01-01",
            "2023-01-3/",
            "2023-01-1",
            "\u{ff}23-01-01",
        ] {
            assert_eq!(parse(text.as_bytes()), None, "{text}");
        }
    }
}

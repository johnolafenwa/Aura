//! Host builtins for the `tz` named IANA time zone module.
//!
//! This module is intentionally isolated from `time_host.rs` so that programs
//! importing only `time` (or neither module) link zero bytes of `jiff` or the
//! IANA time zone database.

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

use aura_core::types::Type;
use jiff::civil::DateTime as CivilDateTime;
use jiff::tz::{AmbiguousOffset, Disambiguation as JiffDisambiguation, TimeZone as JiffTimeZone};
use jiff::Timestamp;

use crate::diag::{Diagnostic, Result};
use crate::integer::IntegerValue;
use crate::runtime_value::host_builtins::HostBuiltinFn;
use crate::runtime_value::{SharedType, TupleValue, Value, VecValue};

const SECONDS_PER_DAY: i64 = 86_400;
/// 0001-01-01T00:00:00Z and 9999-12-31T23:59:59Z as Unix seconds.
pub(crate) const MIN_UNIX_SECONDS: i64 = -62_135_596_800;
pub(crate) const MAX_UNIX_SECONDS: i64 = 253_402_300_799;

pub(crate) const MODE_STRICT: i64 = 0;
pub(crate) const MODE_EARLIER: i64 = 1;
pub(crate) const MODE_LATER: i64 = 2;
pub(crate) const MODE_COMPATIBLE: i64 = 3;

pub(crate) const STATUS_OK: i64 = 0;
pub(crate) const STATUS_AMBIGUOUS: i64 = 1;
pub(crate) const STATUS_SKIPPED: i64 = 2;
pub(crate) const STATUS_INVALID: i64 = 3;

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

#[derive(Clone)]
struct ZoneEntry {
    name: String,
    tz: JiffTimeZone,
}

struct ZoneStore {
    zones: Vec<ZoneEntry>,
    by_name: HashMap<String, i64>,
}

impl ZoneStore {
    fn new() -> Self {
        let mut by_name = HashMap::new();
        by_name.insert("UTC".to_string(), 0);
        Self {
            zones: vec![ZoneEntry {
                name: "UTC".to_string(),
                tz: JiffTimeZone::UTC,
            }],
            by_name,
        }
    }

    fn intern(&mut self, canonical_name: &str, tz: JiffTimeZone) -> i64 {
        if let Some(&id) = self.by_name.get(canonical_name) {
            return id;
        }
        let id = self.zones.len() as i64;
        self.zones.push(ZoneEntry {
            name: canonical_name.to_string(),
            tz,
        });
        self.by_name.insert(canonical_name.to_string(), id);
        id
    }
}

fn store() -> &'static RwLock<ZoneStore> {
    static STORE: OnceLock<RwLock<ZoneStore>> = OnceLock::new();
    STORE.get_or_init(|| RwLock::new(ZoneStore::new()))
}

fn lookup_zone(name: &str) -> Option<i64> {
    if name == "UTC" {
        return Some(0);
    }
    if name.is_empty() {
        return None;
    }
    if let Ok(guard) = store().read() {
        if let Some(&id) = guard.by_name.get(name) {
            return Some(id);
        }
    }
    let tz = jiff::tz::db().get(name).ok()?;
    let canonical = tz.iana_name().unwrap_or(name).to_string();
    let mut guard = store().write().expect("tz zone store lock poisoned");
    Some(guard.intern(&canonical, tz))
}

pub(crate) fn resolve_system_zone(tz: JiffTimeZone) -> Option<i64> {
    if let Some(name) = tz.iana_name().map(str::to_string) {
        if name == "UTC" {
            return Some(0);
        }
        let mut guard = store().write().expect("tz zone store lock poisoned");
        return Some(guard.intern(&name, tz));
    }
    #[cfg(unix)]
    {
        if let Ok(contents) = std::fs::read_to_string("/etc/timezone") {
            let trimmed = contents.trim();
            if !trimmed.is_empty() {
                if let Some(id) = lookup_zone(trimmed) {
                    return Some(id);
                }
            }
        }
    }
    None
}

fn local_zone() -> Option<i64> {
    let tz = JiffTimeZone::try_system().ok()?;
    resolve_system_zone(tz)
}

fn zone_by_id(id: i64) -> Result<ZoneEntry> {
    let guard = store().read().expect("tz zone store lock poisoned");
    usize::try_from(id)
        .ok()
        .and_then(|index| guard.zones.get(index).cloned())
        .ok_or_else(|| Diagnostic::coded("AU4001", format!("`tz`: unknown zone handle `{id}`")))
}

fn available_zones() -> Vec<String> {
    let mut names: Vec<String> = jiff::tz::db()
        .available()
        .map(|name| name.to_string())
        .collect();
    names.sort();
    names.dedup();
    names
}

fn int_val(value: i64) -> Value {
    Value::Int(IntegerValue::from_i64(value))
}

fn tuple_val(element_types: Vec<Type>, elements: Vec<Value>) -> Value {
    Value::Tuple(TupleValue {
        element_types: element_types.into(),
        elements,
    })
}

fn expect_arity(name: &str, args: &[Value], count: usize) -> Result<()> {
    if args.len() == count {
        Ok(())
    } else {
        Err(Diagnostic::coded(
            "AU4001",
            format!("`{name}` expects {count} arguments, found {}", args.len()),
        ))
    }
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

fn str_arg<'a>(args: &'a [Value], index: usize, name: &str) -> Result<&'a str> {
    match &args[index] {
        Value::String(text) => Ok(text.as_str()),
        _ => Err(Diagnostic::coded(
            "AU4001",
            format!("`{name}` expects argument {} to be `str`", index + 1),
        )),
    }
}

fn parse_mode(mode: i64, name: &str) -> Result<i64> {
    match mode {
        MODE_STRICT | MODE_EARLIER | MODE_LATER | MODE_COMPATIBLE => Ok(mode),
        _ => Err(Diagnostic::coded(
            "AU4001",
            format!("`{name}` received unknown disambiguation mode `{mode}`"),
        )),
    }
}

fn clamped_timestamp(unix_seconds: i64, nanos: i64) -> Timestamp {
    let clamped_nanos = nanos.clamp(0, 999_999_999) as i32;
    let min_sec = Timestamp::MIN.as_second();
    let max_sec = Timestamp::MAX.as_second();
    let clamped_sec = unix_seconds.clamp(min_sec, max_sec);
    Timestamp::new(clamped_sec, clamped_nanos).unwrap_or(Timestamp::MAX)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let shifted_month = if month <= 2 { month + 9 } else { month - 3 };
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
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

fn push_number(out: &mut String, value: i64, width: usize, fill: u8) {
    let mut digits = [fill; 20];
    let mut at = digits.len();
    let mut rest = value.unsigned_abs();
    if rest == 0 {
        at -= 1;
        digits[at] = b'0';
    } else {
        while rest > 0 {
            at -= 1;
            digits[at] = b'0' + (rest % 10) as u8;
            rest /= 10;
        }
    }
    let start = at.min(digits.len() - width.min(digits.len()));
    // SAFETY: every byte is an ASCII digit or the ASCII fill byte.
    out.push_str(unsafe { std::str::from_utf8_unchecked(&digits[start..]) });
}

fn push_offset_seconds(out: &mut String, offset_seconds: i64, colon: bool) {
    let sign = if offset_seconds < 0 { '-' } else { '+' };
    let total = offset_seconds.abs();
    let hours = total / 3_600;
    let minutes = (total % 3_600) / 60;
    let seconds = total % 60;
    out.push(sign);
    push_number(out, hours, 2, b'0');
    if colon {
        out.push(':');
    }
    push_number(out, minutes, 2, b'0');
    if seconds != 0 {
        if colon {
            out.push(':');
        }
        push_number(out, seconds, 2, b'0');
    }
}

struct ZonedFields {
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
    nanos: i64,
    offset_seconds: i64,
    weekday: usize,
    day_of_year: i64,
    abbreviation: String,
}

impl ZonedFields {
    fn new(entry: &ZoneEntry, unix_seconds: i64, nanos: i64) -> Self {
        let info = entry
            .tz
            .to_offset_info(clamped_timestamp(unix_seconds, nanos));
        let offset_seconds = i64::from(info.offset().seconds());
        let local = unix_seconds.saturating_add(offset_seconds);
        let days = local.div_euclid(SECONDS_PER_DAY);
        let of_day = local.rem_euclid(SECONDS_PER_DAY);
        let (year, month, day) = civil_from_days(days);
        Self {
            year,
            month,
            day,
            hour: of_day / 3_600,
            minute: (of_day % 3_600) / 60,
            second: of_day % 60,
            nanos: nanos.clamp(0, 999_999_999),
            offset_seconds,
            weekday: (days + 3).rem_euclid(7) as usize,
            day_of_year: days - days_from_civil(year, 1, 1) + 1,
            abbreviation: info.abbreviation().to_string(),
        }
    }

    fn iso_string(&self, zone_name: &str) -> String {
        let mut out = String::with_capacity(40 + zone_name.len());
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
        push_offset_seconds(&mut out, self.offset_seconds, true);
        out.push('[');
        out.push_str(zone_name);
        out.push(']');
        out
    }

    fn format(&self, pattern: &str) -> std::result::Result<String, String> {
        if crate::builtin_limit::active() {
            let bound = (pattern.len() as u64).saturating_add(
                (pattern.bytes().filter(|b| *b == b'%').count() as u64)
                    .saturating_mul(12_u64.max(self.abbreviation.len() as u64)),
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
                'j' => push_number(&mut out, self.day_of_year, 3, b'0'),
                'a' => out.push_str(&WEEKDAYS[self.weekday][..3]),
                'A' => out.push_str(WEEKDAYS[self.weekday]),
                'b' => out.push_str(&MONTHS[self.month as usize - 1][..3]),
                'B' => out.push_str(MONTHS[self.month as usize - 1]),
                'z' => push_offset_seconds(&mut out, self.offset_seconds, false),
                ':' => {
                    if chars.next() != Some('z') {
                        return Err("`%:` must be followed by `z`".to_string());
                    }
                    push_offset_seconds(&mut out, self.offset_seconds, true);
                }
                'Z' => out.push_str(&self.abbreviation),
                '%' => out.push('%'),
                other => return Err(format!("unknown directive `%{other}`")),
            }
        }
        Ok(out)
    }
}

#[derive(Clone, Copy)]
struct CivilInput {
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
    nanos: i64,
}

fn validate_civil(input: CivilInput) -> std::result::Result<(), String> {
    let CivilInput {
        year,
        month,
        day,
        hour,
        minute,
        second,
        nanos,
    } = input;
    if !(1..=9999).contains(&year) {
        return Err(format!("year {year} is outside 1 to 9999"));
    }
    if !(1..=12).contains(&month) {
        return Err(format!("month {month} is outside 1 to 12"));
    }
    if day < 1 || day > days_in_month(year, month) {
        return Err(format!("day {day} is not in month {month} of {year}"));
    }
    if !(0..=23).contains(&hour) {
        return Err(format!("hour {hour} is outside 0 to 23"));
    }
    if !(0..=59).contains(&minute) {
        return Err(format!("minute {minute} is outside 0 to 59"));
    }
    if !(0..=59).contains(&second) {
        return Err(format!("second {second} is outside 0 to 59"));
    }
    if !(0..=999_999_999).contains(&nanos) {
        return Err(format!("nanosecond {nanos} is outside 0 to 999999999"));
    }
    Ok(())
}

fn resolution_tuple(
    status: i64,
    unix_seconds: i64,
    nanos: i64,
    offset_seconds: i64,
    is_dst: bool,
    text: String,
) -> Value {
    let i = || Type::named("int64");
    tuple_val(
        vec![i(), i(), i(), i(), Type::named("bool"), Type::named("str")],
        vec![
            int_val(status),
            int_val(unix_seconds),
            int_val(nanos),
            int_val(offset_seconds),
            Value::Bool(is_dst),
            Value::string(text),
        ],
    )
}

fn resolve_civil(
    entry: &ZoneEntry,
    input: CivilInput,
    mode: i64,
) -> (i64, i64, i64, i64, bool, String) {
    if let Err(message) = validate_civil(input) {
        return (STATUS_INVALID, 0, 0, 0, false, message);
    }
    let CivilInput {
        year,
        month,
        day,
        hour,
        minute,
        second,
        nanos,
    } = input;
    let civil = match CivilDateTime::new(
        year as i16,
        month as i8,
        day as i8,
        hour as i8,
        minute as i8,
        second as i8,
        nanos as i32,
    ) {
        Ok(dt) => dt,
        Err(error) => return (STATUS_INVALID, 0, 0, 0, false, error.to_string()),
    };
    let ambiguous = entry.tz.to_ambiguous_timestamp(civil);
    if mode == MODE_STRICT {
        match ambiguous.offset() {
            AmbiguousOffset::Gap { .. } => {
                return (
                    STATUS_SKIPPED,
                    0,
                    0,
                    0,
                    false,
                    format!(
                        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02} does not exist in {}",
                        entry.name
                    ),
                );
            }
            AmbiguousOffset::Fold { .. } => {
                return (
                    STATUS_AMBIGUOUS,
                    0,
                    0,
                    0,
                    false,
                    format!(
                        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02} occurs twice in {}",
                        entry.name
                    ),
                );
            }
            AmbiguousOffset::Unambiguous { .. } => {}
        }
    }
    let jiff_mode = match mode {
        MODE_EARLIER => JiffDisambiguation::Earlier,
        MODE_LATER => JiffDisambiguation::Later,
        MODE_COMPATIBLE => JiffDisambiguation::Compatible,
        _ => JiffDisambiguation::Reject,
    };
    let ts = match ambiguous.disambiguate(jiff_mode) {
        Ok(ts) => ts,
        Err(error) => return (STATUS_INVALID, 0, 0, 0, false, error.to_string()),
    };
    let unix_seconds = ts.as_second();
    if !(MIN_UNIX_SECONDS..=MAX_UNIX_SECONDS).contains(&unix_seconds) {
        return (
            STATUS_INVALID,
            0,
            0,
            0,
            false,
            "the year is outside 1 to 9999".to_string(),
        );
    }
    let info = entry.tz.to_offset_info(ts);
    (
        STATUS_OK,
        unix_seconds,
        i64::from(ts.subsec_nanosecond()),
        i64::from(info.offset().seconds()),
        info.dst().is_dst(),
        info.abbreviation().to_string(),
    )
}

struct Reader<'a> {
    rest: &'a str,
}

impl<'a> Reader<'a> {
    fn preview(&self) -> String {
        self.rest.chars().take(12).collect()
    }

    fn digits(&mut self, min: usize, max: usize, what: &str) -> std::result::Result<i64, String> {
        let bytes = self.rest.as_bytes();
        let mut count = 0;
        let mut value = 0_i64;
        while count < max && count < bytes.len() && bytes[count].is_ascii_digit() {
            value = value * 10 + i64::from(bytes[count] - b'0');
            count += 1;
        }
        if count < min {
            return Err(format!("expected {what} at `{}`", self.preview()));
        }
        self.rest = &self.rest[count..];
        Ok(value)
    }

    fn literal(&mut self, expected: char) -> std::result::Result<(), String> {
        match self.rest.strip_prefix(expected) {
            Some(rest) => {
                self.rest = rest;
                Ok(())
            }
            None => Err(format!("expected `{expected}` at `{}`", self.preview())),
        }
    }

    fn name(
        &mut self,
        names: &[&str],
        short: bool,
        what: &str,
    ) -> std::result::Result<usize, String> {
        for (index, name) in names.iter().enumerate() {
            let name = if short { &name[..3] } else { name };
            if self.rest.len() >= name.len()
                && self.rest.is_char_boundary(name.len())
                && self.rest[..name.len()].eq_ignore_ascii_case(name)
            {
                self.rest = &self.rest[name.len()..];
                return Ok(index);
            }
        }
        Err(format!("expected {what} at `{}`", self.preview()))
    }

    fn fraction(&mut self) -> std::result::Result<i64, String> {
        let before = self.rest.len();
        let value = self.digits(1, 9, "a fraction of a second")?;
        let digits = before - self.rest.len();
        Ok(value * 10_i64.pow(9 - digits as u32))
    }

    fn offset_seconds(&mut self) -> std::result::Result<i64, String> {
        if let Some(rest) = self
            .rest
            .strip_prefix('Z')
            .or_else(|| self.rest.strip_prefix('z'))
        {
            self.rest = rest;
            return Ok(0);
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
        Ok(sign * (hours * 3_600 + minutes * 60))
    }

    fn abbreviation(&mut self) -> std::result::Result<String, String> {
        let bytes = self.rest.as_bytes();
        let mut count = 0;
        while count < bytes.len()
            && count < 12
            && (bytes[count].is_ascii_alphanumeric()
                || bytes[count] == b'+'
                || bytes[count] == b'-')
        {
            count += 1;
        }
        if count == 0 {
            return Err(format!(
                "expected a time zone abbreviation at `{}`",
                self.preview()
            ));
        }
        let token = self.rest[..count].to_string();
        self.rest = &self.rest[count..];
        Ok(token)
    }
}

#[derive(Default)]
struct ParsedLocal {
    year: Option<i64>,
    month: Option<i64>,
    day: Option<i64>,
    hour: Option<i64>,
    hour12: Option<i64>,
    afternoon: Option<bool>,
    minute: Option<i64>,
    second: Option<i64>,
    nanos: i64,
    offset_seconds: Option<i64>,
    abbreviation: Option<String>,
}

fn parse_in_zone(
    entry: &ZoneEntry,
    text: &str,
    pattern: &str,
    mode: i64,
) -> (i64, i64, i64, i64, bool, String) {
    let mut reader = Reader { rest: text };
    let mut parsed = ParsedLocal::default();
    let mut chars = pattern.chars();
    while let Some(ch) = chars.next() {
        if ch != '%' {
            if ch.is_whitespace() {
                reader.rest = reader.rest.trim_start();
            } else if let Err(message) = reader.literal(ch) {
                return (STATUS_INVALID, 0, 0, 0, false, message);
            }
            continue;
        }
        let Some(directive) = chars.next() else {
            return (
                STATUS_INVALID,
                0,
                0,
                0,
                false,
                "the pattern ends with a lone `%`".to_string(),
            );
        };
        let step: std::result::Result<(), String> = match directive {
            'Y' => reader
                .digits(4, 4, "four year digits")
                .map(|v| parsed.year = Some(v)),
            'y' => reader.digits(2, 2, "two year digits").map(|short| {
                parsed.year = Some(if short >= 69 {
                    1900 + short
                } else {
                    2000 + short
                });
            }),
            'm' => reader
                .digits(1, 2, "a month")
                .map(|v| parsed.month = Some(v)),
            'd' => reader.digits(1, 2, "a day").map(|v| parsed.day = Some(v)),
            'e' => {
                reader.rest = reader.rest.trim_start();
                reader.digits(1, 2, "a day").map(|v| parsed.day = Some(v))
            }
            'H' => reader
                .digits(1, 2, "an hour")
                .map(|v| parsed.hour = Some(v)),
            'I' => reader
                .digits(1, 2, "an hour")
                .map(|v| parsed.hour12 = Some(v)),
            'p' => reader
                .name(&["AM", "PM"], false, "AM or PM")
                .map(|v| parsed.afternoon = Some(v == 1)),
            'M' => reader
                .digits(1, 2, "a minute")
                .map(|v| parsed.minute = Some(v)),
            'S' => reader
                .digits(1, 2, "a second")
                .map(|v| parsed.second = Some(v)),
            'f' => reader.fraction().map(|v| parsed.nanos = v),
            'a' => reader.name(&WEEKDAYS, true, "a weekday name").map(|_| ()),
            'A' => reader.name(&WEEKDAYS, false, "a weekday name").map(|_| ()),
            'b' => reader
                .name(&MONTHS, true, "a month name")
                .map(|v| parsed.month = Some(v as i64 + 1)),
            'B' => reader
                .name(&MONTHS, false, "a month name")
                .map(|v| parsed.month = Some(v as i64 + 1)),
            'z' => reader
                .offset_seconds()
                .map(|v| parsed.offset_seconds = Some(v)),
            ':' => {
                if chars.next() != Some('z') {
                    Err("`%:` must be followed by `z`".to_string())
                } else {
                    reader
                        .offset_seconds()
                        .map(|v| parsed.offset_seconds = Some(v))
                }
            }
            'Z' => reader.abbreviation().map(|v| parsed.abbreviation = Some(v)),
            '%' => reader.literal('%'),
            'j' => Err("`%j` cannot be parsed".to_string()),
            other => Err(format!("unknown directive `%{other}`")),
        };
        if let Err(message) = step {
            return (STATUS_INVALID, 0, 0, 0, false, message);
        }
    }
    if !reader.rest.is_empty() {
        return (
            STATUS_INVALID,
            0,
            0,
            0,
            false,
            format!("unexpected text `{}` at the end", reader.preview()),
        );
    }
    let Some(year) = parsed.year else {
        return (
            STATUS_INVALID,
            0,
            0,
            0,
            false,
            "the pattern reads no year".to_string(),
        );
    };
    let month = parsed.month.unwrap_or(1);
    let day = parsed.day.unwrap_or(1);
    let hour = match (parsed.hour, parsed.hour12) {
        (Some(hour), _) => hour,
        (None, Some(hour12)) => {
            if !(1..=12).contains(&hour12) {
                return (
                    STATUS_INVALID,
                    0,
                    0,
                    0,
                    false,
                    format!("hour {hour12} is outside 1 to 12"),
                );
            }
            hour12 % 12
                + if parsed.afternoon == Some(true) {
                    12
                } else {
                    0
                }
        }
        (None, None) => 0,
    };
    let minute = parsed.minute.unwrap_or(0);
    let second = parsed.second.unwrap_or(0);

    let input = CivilInput {
        year,
        month,
        day,
        hour,
        minute,
        second,
        nanos: parsed.nanos,
    };
    let resolved = if let Some(explicit_offset) = parsed.offset_seconds {
        if let Err(message) = validate_civil(input) {
            return (STATUS_INVALID, 0, 0, 0, false, message);
        }
        let unix_seconds = days_from_civil(year, month, day) * SECONDS_PER_DAY
            + hour * 3_600
            + minute * 60
            + second
            - explicit_offset;
        if !(MIN_UNIX_SECONDS..=MAX_UNIX_SECONDS).contains(&unix_seconds) {
            return (
                STATUS_INVALID,
                0,
                0,
                0,
                false,
                "the year is outside 1 to 9999".to_string(),
            );
        }
        let info = entry
            .tz
            .to_offset_info(clamped_timestamp(unix_seconds, parsed.nanos));
        (
            STATUS_OK,
            unix_seconds,
            parsed.nanos,
            i64::from(info.offset().seconds()),
            info.dst().is_dst(),
            info.abbreviation().to_string(),
        )
    } else {
        resolve_civil(entry, input, mode)
    };

    if resolved.0 == STATUS_OK {
        if let Some(expected_abbr) = parsed.abbreviation {
            if !expected_abbr.eq_ignore_ascii_case(&resolved.5) {
                return (
                    STATUS_INVALID,
                    0,
                    0,
                    0,
                    false,
                    format!(
                        "zone abbreviation `{expected_abbr}` does not match `{}` in {}",
                        resolved.5, entry.name
                    ),
                );
            }
        }
    }
    resolved
}

/// `tz::__aura_lookup(name: str) -> int64`
pub fn host_tz_lookup(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "tz::__aura_lookup";
    expect_arity(name, &args, 1)?;
    let zone_name = str_arg(&args, 0, name)?;
    Ok(int_val(lookup_zone(zone_name).unwrap_or(-1)))
}

/// `tz::__aura_local(kind: int64) -> int64`
pub fn host_tz_local(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "tz::__aura_local";
    expect_arity(name, &args, 1)?;
    let _ = int_arg(&args, 0, name)?;
    Ok(int_val(local_zone().unwrap_or(-1)))
}

/// `tz::__aura_name(zone_id: int64) -> str`
pub fn host_tz_name(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "tz::__aura_name";
    expect_arity(name, &args, 1)?;
    let entry = zone_by_id(int_arg(&args, 0, name)?)?;
    Ok(Value::string(entry.name))
}

/// `tz::__aura_available(kind: int64) -> list[str]`
pub fn host_tz_available(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "tz::__aura_available";
    expect_arity(name, &args, 1)?;
    let _ = int_arg(&args, 0, name)?;
    let elements = available_zones().into_iter().map(Value::string).collect();
    Ok(Value::Vec(VecValue {
        element_type: SharedType::named("str"),
        elements,
        str_view: Default::default(),
    }))
}

/// `tz::__aura_offset_info(zone_id: int64, seconds: int64, nanos: int64) -> (int64, bool, str)`
pub fn host_tz_offset_info(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "tz::__aura_offset_info";
    expect_arity(name, &args, 3)?;
    let entry = zone_by_id(int_arg(&args, 0, name)?)?;
    let seconds = int_arg(&args, 1, name)?;
    let nanos = int_arg(&args, 2, name)?;
    let info = entry.tz.to_offset_info(clamped_timestamp(seconds, nanos));
    Ok(tuple_val(
        vec![
            Type::named("int64"),
            Type::named("bool"),
            Type::named("str"),
        ],
        vec![
            int_val(i64::from(info.offset().seconds())),
            Value::Bool(info.dst().is_dst()),
            Value::string(info.abbreviation().to_string()),
        ],
    ))
}

/// `tz::__aura_resolve(...) -> (int64, int64, int64, int64, bool, str)`
pub fn host_tz_resolve(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "tz::__aura_resolve";
    expect_arity(name, &args, 9)?;
    let entry = zone_by_id(int_arg(&args, 0, name)?)?;
    let input = CivilInput {
        year: int_arg(&args, 1, name)?,
        month: int_arg(&args, 2, name)?,
        day: int_arg(&args, 3, name)?,
        hour: int_arg(&args, 4, name)?,
        minute: int_arg(&args, 5, name)?,
        second: int_arg(&args, 6, name)?,
        nanos: int_arg(&args, 7, name)?,
    };
    let mode = parse_mode(int_arg(&args, 8, name)?, name)?;
    let (status, unix_seconds, resolved_nanos, offset_seconds, is_dst, text) =
        resolve_civil(&entry, input, mode);
    Ok(resolution_tuple(
        status,
        unix_seconds,
        resolved_nanos,
        offset_seconds,
        is_dst,
        text,
    ))
}

/// `tz::__aura_format(zone_id: int64, seconds: int64, nanos: int64, pattern: str) -> (bool, str)`
pub fn host_tz_format(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "tz::__aura_format";
    expect_arity(name, &args, 4)?;
    let entry = zone_by_id(int_arg(&args, 0, name)?)?;
    let seconds = int_arg(&args, 1, name)?;
    let nanos = int_arg(&args, 2, name)?;
    let pattern = str_arg(&args, 3, name)?;
    let (ok, text) = match ZonedFields::new(&entry, seconds, nanos).format(pattern) {
        Ok(formatted) => (true, formatted),
        Err(message) => (false, message),
    };
    Ok(tuple_val(
        vec![Type::named("bool"), Type::named("str")],
        vec![Value::Bool(ok), Value::string(text)],
    ))
}

/// `tz::__aura_iso_string(zone_id: int64, seconds: int64, nanos: int64) -> str`
pub fn host_tz_iso_string(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "tz::__aura_iso_string";
    expect_arity(name, &args, 3)?;
    let entry = zone_by_id(int_arg(&args, 0, name)?)?;
    let seconds = int_arg(&args, 1, name)?;
    let nanos = int_arg(&args, 2, name)?;
    Ok(Value::string(
        ZonedFields::new(&entry, seconds, nanos).iso_string(&entry.name),
    ))
}

/// `tz::__aura_parse(zone_id: int64, text: str, pattern: str, mode: int64) -> (int64, int64, int64, int64, bool, str)`
pub fn host_tz_parse(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "tz::__aura_parse";
    expect_arity(name, &args, 4)?;
    let entry = zone_by_id(int_arg(&args, 0, name)?)?;
    let text = str_arg(&args, 1, name)?;
    let pattern = str_arg(&args, 2, name)?;
    let mode = parse_mode(int_arg(&args, 3, name)?, name)?;
    let (status, unix_seconds, resolved_nanos, offset_seconds, is_dst, text_out) =
        parse_in_zone(&entry, text, pattern, mode);
    Ok(resolution_tuple(
        status,
        unix_seconds,
        resolved_nanos,
        offset_seconds,
        is_dst,
        text_out,
    ))
}

/// Resolves a `tz::__aura_*` host function by qualified name.
pub fn tz_host_function(name: &str) -> Option<HostBuiltinFn> {
    let function: HostBuiltinFn = match name {
        "tz::__aura_lookup" => host_tz_lookup,
        "tz::__aura_local" => host_tz_local,
        "tz::__aura_name" => host_tz_name,
        "tz::__aura_available" => host_tz_available,
        "tz::__aura_offset_info" => host_tz_offset_info,
        "tz::__aura_resolve" => host_tz_resolve,
        "tz::__aura_format" => host_tz_format,
        "tz::__aura_iso_string" => host_tz_iso_string,
        "tz::__aura_parse" => host_tz_parse,
        _ => return None,
    };
    Some(function)
}

#[cfg(test)]
#[path = "tz_host_tests.rs"]
mod tests;

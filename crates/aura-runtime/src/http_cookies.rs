use super::*;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_COOKIE_BYTES: usize = 4096;
const MAX_COOKIES: usize = 256;
const MAX_COOKIE_HEADER_BYTES: usize = 16 * 1024;

#[derive(Deserialize, Serialize)]
struct Cookie {
    name: String,
    value: String,
    domain: String,
    path: String,
    host_only: bool,
    secure: bool,
    expires: Option<i64>,
}

pub(super) fn jar_from_value(value: &Value, call: &str) -> Result<Option<SyncValue>> {
    let value = match value {
        Value::Union(union) => &union.payload,
        value => value,
    };
    match value {
        Value::Unit => return Ok(None),
        // The native backend represents a sync wrapper by its handle box.
        Value::Sync(cell) if cell.type_name() == "sync.Cell" => {
            return Ok(Some(cell.clone()));
        }
        _ => {}
    }
    let cell = (|| {
        let Value::Instance(mutex) = value else {
            return None;
        };
        let cell = mutex.fields.get("cell")?;
        let Value::Sync(cell) = cell.as_ref() else {
            return None;
        };
        Some(cell.clone())
    })();
    cell.map(Some)
        .ok_or_else(|| http_argument_error(call, "expects a cookie jar mutex"))
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs() as i64)
}

fn with_jar<T>(jar: &SyncValue, action: impl FnOnce(&mut Vec<Cookie>, i64) -> T) -> io::Result<T> {
    let io_error = |error: Diagnostic| io::Error::other(error.message);
    let held = jar.take().map_err(io_error)?;
    let mut cookies: Vec<Cookie> = match &held {
        Value::String(text) if text.is_empty() => Vec::new(),
        Value::String(text) => match serde_json::from_str(text) {
            Ok(cookies) => cookies,
            Err(error) => {
                jar.put(held).map_err(io_error)?;
                return Err(io::Error::new(io::ErrorKind::InvalidData, error));
            }
        },
        _ => {
            jar.put(held).map_err(io_error)?;
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid HTTP cookie jar",
            ));
        }
    };
    let now = now();
    cookies.retain(|cookie| cookie.expires.is_none_or(|expires| expires > now));
    let value = action(&mut cookies, now);
    let encoded = serde_json::to_string(&cookies);
    match encoded {
        Ok(text) => jar.put(Value::string(text)).map_err(io_error)?,
        Err(error) => {
            jar.put(held).map_err(io_error)?;
            return Err(io::Error::other(error));
        }
    }
    Ok(value)
}

pub(super) fn cookie_header(
    jar: &SyncValue,
    target: &PoolKey,
    url: &Url,
) -> io::Result<Option<String>> {
    with_jar(jar, |cookies, _| {
        let mut selected: Vec<_> = cookies
            .iter()
            .filter(|cookie| {
                (!cookie.secure || target.tls)
                    && (cookie.domain == target.host
                        || (!cookie.host_only && domain_match(&target.host, &cookie.domain)))
                    && path_match(url.path(), &cookie.path)
            })
            .collect();
        // Stable sorting preserves creation order for equally long paths.
        selected.sort_by_key(|cookie| std::cmp::Reverse(cookie.path.len()));
        let mut header = String::new();
        for cookie in selected {
            if header.len() + cookie.name.len() + cookie.value.len() + 3 > MAX_COOKIE_HEADER_BYTES {
                break;
            }
            if !header.is_empty() {
                header.push_str("; ");
            }
            header.push_str(&cookie.name);
            header.push('=');
            header.push_str(&cookie.value);
        }
        (!header.is_empty()).then_some(header)
    })
}

pub(super) fn store_response(
    jar: &SyncValue,
    target: &PoolKey,
    url: &Url,
    headers: &[(String, String)],
) -> io::Result<()> {
    let mut fields = headers
        .iter()
        .filter(|(name, _)| name == "set-cookie")
        .peekable();
    if fields.peek().is_none() {
        return Ok(());
    }
    with_jar(jar, |cookies, now| {
        for (_, value) in fields {
            let Some(cookie) = Cookie::parse(value, target, url, now) else {
                continue;
            };
            if !target.tls
                && cookies.iter().any(|old| {
                    old.secure
                        && old.name == cookie.name
                        && (domain_match(&cookie.domain, &old.domain)
                            || domain_match(&old.domain, &cookie.domain))
                        && path_match(&cookie.path, &old.path)
                })
            {
                continue;
            }
            let previous = cookies.iter().position(|old| {
                old.name == cookie.name && old.domain == cookie.domain && old.path == cookie.path
            });
            match (previous, cookie.expires.is_some_and(|expiry| expiry <= now)) {
                (Some(index), true) => {
                    cookies.remove(index);
                }
                (None, true) => {}
                (Some(index), false) => cookies[index] = cookie,
                (None, false) => {
                    if cookies.len() == MAX_COOKIES {
                        cookies.remove(0);
                    }
                    cookies.push(cookie);
                }
            }
        }
    })
}

impl Cookie {
    fn parse(field: &str, target: &PoolKey, url: &Url, now: i64) -> Option<Self> {
        if field.len() > MAX_COOKIE_BYTES {
            return None;
        }
        let mut components = field.split(';');
        let (name, value) = components.next()?.split_once('=')?;
        let name = name.trim();
        let value = value.trim();
        let unquoted = value
            .strip_prefix('"')
            .and_then(|value| value.strip_suffix('"'))
            .unwrap_or(value);
        if name.is_empty()
            || validate_http_header_name(name).is_err()
            || !unquoted.bytes().all(
                |byte| matches!(byte, 0x21 | 0x23..=0x2b | 0x2d..=0x3a | 0x3c..=0x5b | 0x5d..=0x7e),
            )
        {
            return None;
        }
        let mut domain = None;
        let mut path = None;
        let mut secure = false;
        let mut max_age = None;
        let mut expires = None;
        for attribute in components {
            let (key, value) = attribute.split_once('=').unwrap_or((attribute, ""));
            let key = key.trim();
            let value = value.trim();
            if key.eq_ignore_ascii_case("domain") && !value.is_empty() {
                domain = Some(value.trim_start_matches('.'));
            } else if key.eq_ignore_ascii_case("path") {
                path = value.starts_with('/').then_some(value);
            } else if key.eq_ignore_ascii_case("secure") {
                secure = true;
            } else if key.eq_ignore_ascii_case("max-age") {
                if let Some(age) = max_age_seconds(value) {
                    max_age = Some(now.saturating_add(age));
                }
            } else if key.eq_ignore_ascii_case("expires") {
                if let Some(timestamp) = cookie_date(value) {
                    expires = Some(timestamp);
                }
            }
        }
        if secure && !target.tls {
            return None;
        }
        let host = &target.host;
        let (domain, host_only) = match domain {
            None => (host.clone(), true),
            Some(raw) => {
                let candidate = url::Host::parse(raw).ok()?.to_string();
                if !domain_match(host, &candidate) || candidate.ends_with('.') {
                    return None;
                }
                if psl::suffix_str(&candidate) == Some(candidate.as_str()) {
                    if &candidate != host {
                        return None;
                    }
                    (candidate, true)
                } else {
                    (candidate, false)
                }
            }
        };
        let path = path.unwrap_or_else(|| default_path(url.path()));
        if (name.starts_with("__Secure-") && !secure)
            || (name.starts_with("__Host-") && (!secure || !host_only || path != "/"))
        {
            return None;
        }
        Some(Self {
            name: name.to_string(),
            value: value.to_string(),
            domain,
            path: path.to_string(),
            host_only,
            secure,
            expires: max_age.or(expires),
        })
    }
}

fn domain_match(host: &str, domain: &str) -> bool {
    host == domain
        || (host.parse::<IpAddr>().is_err()
            && host
                .strip_suffix(domain)
                .is_some_and(|prefix| prefix.ends_with('.')))
}

fn default_path(path: &str) -> &str {
    match path.rsplit_once('/') {
        Some((directory, _)) if !directory.is_empty() => directory,
        _ => "/",
    }
}

fn path_match(path: &str, cookie: &str) -> bool {
    path == cookie
        || path
            .strip_prefix(cookie)
            .is_some_and(|suffix| cookie.ends_with('/') || suffix.starts_with('/'))
}

fn max_age_seconds(text: &str) -> Option<i64> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if text.starts_with('-') {
        Some(0)
    } else {
        Some(text.parse::<i64>().unwrap_or(i64::MAX))
    }
}

fn cookie_date(text: &str) -> Option<i64> {
    use time::{Date, Month, PrimitiveDateTime, Time};

    let mut clock = None;
    let mut day = None;
    let mut month = None;
    let mut year = None;
    let mut tokens =
        text.split(|ch: char| matches!(ch, '\t' | ' '..='/' | ';'..='@' | '['..='`' | '{'..='~'));
    for token in tokens.by_ref().filter(|token| !token.is_empty()) {
        let digits = token
            .as_bytes()
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        if clock.is_none() && token.contains(':') {
            let (hour, rest) = token.split_once(':')?;
            let (minute, second) = rest.split_once(':')?;
            let second: String = second.chars().take_while(char::is_ascii_digit).collect();
            clock = Time::from_hms(
                hour.parse().ok()?,
                minute.parse().ok()?,
                second.parse().ok()?,
            )
            .ok();
        } else if day.is_none() && (1..=2).contains(&digits) {
            day = token[..digits].parse::<u8>().ok();
        } else if let Some(prefix) = token.get(..3).filter(|_| month.is_none()) {
            let months = [
                "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
            ];
            if let Some(index) = months
                .iter()
                .position(|name| prefix.eq_ignore_ascii_case(name))
            {
                month = Month::try_from((index + 1) as u8).ok();
            } else if year.is_none() && (2..=4).contains(&digits) {
                year = token[..digits].parse::<i32>().ok();
            }
        } else if year.is_none() && (2..=4).contains(&digits) {
            year = token[..digits].parse::<i32>().ok();
        }
    }
    let year = match year? {
        0..=69 => year? + 2000,
        70..=99 => year? + 1900,
        year if year >= 1601 => year,
        _ => return None,
    };
    let date = Date::from_calendar_date(year, month?, day?).ok()?;
    Some(
        PrimitiveDateTime::new(date, clock?)
            .assume_utc()
            .unix_timestamp(),
    )
}

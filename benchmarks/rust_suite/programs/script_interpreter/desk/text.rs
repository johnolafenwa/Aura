use super::*;
use arrays::{pos, relative};

pub(super) fn number(value: i64, key: &str, a: &[Val]) -> Run {
    match key {
        "toString" => {
            arity(a, 0, 1)?;
            let radix = bounded(a.first().unwrap_or(&Num(10)).num()?, 2, 36)? as u64;
            let mut n = value.unsigned_abs();
            let mut digits = Vec::new();
            loop {
                digits.push(char::from_digit((n % radix) as u32, radix as u32).unwrap());
                n /= radix;
                if n == 0 {
                    break;
                }
            }
            if value < 0 {
                digits.push('-')
            }
            Ok(string(digits.into_iter().rev().collect::<String>()))
        }
        "toFixed" => {
            arity(a, 0, 1)?;
            let places = bounded(a.first().unwrap_or(&Num(0)).num()?, 0, 20)? as usize;
            let mut out = value.to_string();
            if places > 0 {
                out.push('.');
                out.push_str(&"0".repeat(places))
            }
            Ok(string(out))
        }
        _ => Err(Fault("type")),
    }
}
fn clamped(arg: Option<&Val>, len: usize, default: usize) -> Run<usize> {
    match arg {
        Some(v) => Ok(v.num()?.clamp(0, len as i64) as usize),
        None => Ok(default),
    }
}
impl Vm<'_> {
    pub(super) fn str_op(&mut self, s: S, key: &str, a: &[Val]) -> Run {
        let n = s.len();
        match key {
            "at" | "charAt" | "charCodeAt" => {
                exact(a, 1)?;
                let mut i = a[0].num()?;
                if key == "at" {
                    i = relative(i, n)
                }
                Ok(match s.as_bytes().get(i as usize) {
                    Some(b) if key == "charCodeAt" => Num(*b as i64),
                    Some(b) => string((*b as char).to_string()),
                    None => match key {
                        "at" => Undef,
                        "charAt" => string(""),
                        _ => Num(-1),
                    },
                })
            }
            "slice" | "substring" => {
                arity(a, 0, 2)?;
                if key == "slice" {
                    let l = pos(a.first(), n, 0)?;
                    let r = pos(a.get(1), n, n)?;
                    Ok(string(&s[l..r.max(l)]))
                } else {
                    let l = clamped(a.first(), n, 0)?;
                    let r = clamped(a.get(1), n, n)?;
                    Ok(string(&s[l.min(r)..l.max(r)]))
                }
            }
            "indexOf" | "lastIndexOf" | "includes" | "startsWith" => {
                arity(a, 1, 2)?;
                let needle = self.text(&a[0]);
                let i = clamped(a.get(1), n, if key == "lastIndexOf" { n } else { 0 })?;
                Ok(match key {
                    "lastIndexOf" => Num(s[..(i + needle.len()).min(n)]
                        .rfind(&needle)
                        .map_or(-1, |j| j as i64)),
                    "indexOf" => Num(s[i..].find(&needle).map_or(-1, |j| (i + j) as i64)),
                    "includes" => Bool(s[i..].contains(&needle)),
                    _ => Bool(s[i..].starts_with(&needle)),
                })
            }
            "endsWith" | "localeCompare" | "split" => {
                exact(a, 1)?;
                let arg = self.text(&a[0]);
                Ok(match key {
                    "endsWith" => Bool(s.ends_with(&arg)),
                    "localeCompare" => Num(s.as_ref().cmp(&arg) as i64),
                    _ => self.array(if arg.is_empty() {
                        s.chars().map(|c| string(c.to_string())).collect()
                    } else {
                        s.split(&arg).map(string).collect()
                    }),
                })
            }
            "trim" | "trimStart" | "trimEnd" | "toUpperCase" | "toLowerCase" => {
                exact(a, 0)?;
                Ok(match key {
                    "trim" => string(s.trim_ascii()),
                    "trimStart" => string(s.trim_ascii_start()),
                    "trimEnd" => string(s.trim_ascii_end()),
                    "toUpperCase" => string(s.to_ascii_uppercase()),
                    _ => string(s.to_ascii_lowercase()),
                })
            }
            "repeat" => {
                exact(a, 1)?;
                Ok(string(s.repeat(bounded(a[0].num()?, 0, 100000)? as usize)))
            }
            "padStart" | "padEnd" => {
                arity(a, 1, 2)?;
                let width = bounded(a[0].num()?, 0, 100000)? as usize;
                let pad = a.get(1).map(|v| self.text(v)).unwrap_or_else(|| " ".into());
                if pad.is_empty() || width <= n {
                    return Ok(Str(s));
                }
                let extra = width - n;
                let prefix = pad.repeat(extra.div_ceil(pad.len()));
                let fill = &prefix[..extra];
                Ok(string(if key == "padStart" {
                    format!("{fill}{s}")
                } else {
                    format!("{s}{fill}")
                }))
            }
            "replace" | "replaceAll" => {
                exact(a, 2)?;
                let search = self.text(&a[0]);
                ensure(!search.is_empty(), "range")?;
                let mut end = 0;
                let mut out = String::new();
                for (i, matched) in s.match_indices(&search) {
                    out.push_str(&s[end..i]);
                    let value = match &a[1] {
                        Val::Function(f) => {
                            self.call(*f, Undef, &[string(matched), Num(i as i64), Str(s.clone())])?
                        }
                        v => v.clone(),
                    };
                    out.push_str(&self.text(&value));
                    end = i + matched.len();
                    if key == "replace" {
                        break;
                    }
                }
                out.push_str(&s[end..]);
                Ok(string(out))
            }
            "concat" => {
                let mut out = s.to_string();
                for v in a {
                    out.push_str(&self.text(v))
                }
                Ok(string(out))
            }
            _ => Err(Fault("type")),
        }
    }
}

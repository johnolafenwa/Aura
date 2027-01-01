//! The functions that expressions can call.

use crate::evaluate::{add, Error};
use crate::json;
use crate::text;
use crate::value::Value;
use std::cmp::Ordering;

macro_rules! functions {
    ($($name:literal $variant:ident $arguments:literal,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub enum Function {
            $($variant,)*
        }

        impl Function {
            /// The function with a name and how many arguments it takes.
            pub fn find(name: &str) -> Option<(Function, usize)> {
                match name {
                    $($name => Some((Function::$variant, $arguments)),)*
                    _ => None,
                }
            }
        }
    };
}

functions! {
    "str" Str 1, "json" Json 1, "parse" Parse 1, "len" Len 1, "int" Int 1, "lower" Lower 1,
    "upper" Upper 1, "trim" Trim 1, "contains" Contains 2, "starts" Starts 2, "replace" Replace 3,
    "split" Split 2, "lines" Lines 1, "words" Words 1, "join" Join 2, "slice" Slice 3,
    "first" First 1, "last" Last 1, "sum" Sum 1, "min" Min 2, "max" Max 2, "sort" Sort 1,
    "unique" Unique 1, "keys" Keys 1, "get" Get 3, "range" Range 1, "tokens" Tokens 1, "if" If 3,
    "clip" Clip 2,
}

fn text_of(value: &Value) -> Result<&str, Error> {
    value.as_text().ok_or(Error::Type)
}

fn int_of(value: &Value) -> Result<i64, Error> {
    value.as_int().ok_or(Error::Type)
}

fn list_of(value: &Value) -> Result<&[Value], Error> {
    value.as_list().ok_or(Error::Type)
}

fn texts<'a>(parts: impl Iterator<Item = &'a str>) -> Value {
    Value::List(parts.map(Value::text).collect())
}

/// The whole number that a text says, null when it doesn't or when that is too large.
fn read_int(text: &str) -> Value {
    if text.starts_with('+') {
        return Value::Null;
    }
    text.parse().map_or(Value::Null, Value::Int)
}

fn contains(all: &Value, part: &Value) -> Result<bool, Error> {
    match all {
        Value::Text(all) => Ok(all.contains(text_of(part)?)),
        Value::List(items) => Ok(items.contains(part)),
        Value::Object(entries) => Ok(entries.contains_key(text_of(part)?)),
        _ => Err(Error::Type),
    }
}

fn slice(value: &Value, from: &Value, to: &Value) -> Result<Value, Error> {
    let length = match value {
        Value::Text(text) => text.chars().count(),
        Value::List(items) => items.len(),
        _ => return Err(Error::Type),
    };
    let place = |bound: &Value| Ok(int_of(bound)?.clamp(0, length as i64) as usize);
    let (from, to) = (place(from)?, place(to)?);
    let count = to.saturating_sub(from);
    Ok(match value {
        Value::Text(text) => Value::Text(text.chars().skip(from).take(count).collect()),
        Value::List(items) => Value::List(items.iter().skip(from).take(count).cloned().collect()),
        _ => unreachable!("checked above"),
    })
}

fn sort(items: &[Value]) -> Result<Value, Error> {
    let all_ints = items.iter().all(|item| matches!(item, Value::Int(_)));
    let all_texts = items.iter().all(|item| matches!(item, Value::Text(_)));
    if !all_ints && !all_texts {
        return Err(Error::Type);
    }
    let mut sorted = items.to_vec();
    sorted.sort_by(|a, b| a.compare(b).unwrap_or(Ordering::Equal));
    Ok(Value::List(sorted))
}

/// Calls a function with as many arguments as it takes. `if` is evaluated elsewhere.
pub fn call(function: Function, args: &[Value]) -> Result<Value, Error> {
    let x = &args[0];
    Ok(match function {
        Function::Str => Value::Text(x.display()),
        Function::Json => Value::Text(x.canonical()),
        Function::Parse => json::parse(text_of(x)?).unwrap_or(Value::Null),
        Function::Len => Value::size(match x {
            Value::Text(text) => text.chars().count(),
            Value::List(items) => items.len(),
            Value::Object(entries) => entries.len(),
            _ => return Err(Error::Type),
        }),
        Function::Int => match x {
            Value::Int(int) => Value::Int(*int),
            Value::Float(float) => Value::Int(*float as i64),
            Value::Text(text) => read_int(text),
            _ => return Err(Error::Type),
        },
        Function::Lower => Value::Text(text_of(x)?.to_ascii_lowercase()),
        Function::Upper => Value::Text(text_of(x)?.to_ascii_uppercase()),
        Function::Trim => Value::text(text::trim(text_of(x)?)),
        Function::Contains => Value::Bool(contains(x, &args[1])?),
        Function::Starts => Value::Bool(text_of(x)?.starts_with(text_of(&args[1])?)),
        Function::Replace => {
            let (all, old, new) = (text_of(x)?, text_of(&args[1])?, text_of(&args[2])?);
            if old.is_empty() {
                return Err(Error::Type);
            }
            Value::Text(all.replace(old, new))
        }
        Function::Split => {
            let (all, separator) = (text_of(x)?, text_of(&args[1])?);
            if separator.is_empty() {
                return Err(Error::Type);
            }
            texts(all.split(separator))
        }
        Function::Lines => texts(text::lines(text_of(x)?)),
        Function::Words => texts(text_of(x)?.split(text::SPACE).filter(|w| !w.is_empty())),
        Function::Join => {
            let (items, separator) = (list_of(x)?, text_of(&args[1])?);
            let items: Vec<String> = items.iter().map(Value::display).collect();
            Value::Text(items.join(separator))
        }
        Function::Slice => slice(x, &args[1], &args[2])?,
        Function::First => list_of(x)?.first().cloned().unwrap_or(Value::Null),
        Function::Last => list_of(x)?.last().cloned().unwrap_or(Value::Null),
        Function::Sum => {
            let mut total = Value::Int(0);
            for item in list_of(x)? {
                if !matches!(item, Value::Int(_) | Value::Float(_)) {
                    return Err(Error::Type);
                }
                total = add(&total, item)?;
            }
            total
        }
        Function::Min | Function::Max => {
            let y = &args[1];
            let order = y.compare(x).ok_or(Error::Type)?;
            let wanted = if function == Function::Min {
                Ordering::Less
            } else {
                Ordering::Greater
            };
            if order == wanted { y } else { x }.clone()
        }
        Function::Sort => sort(list_of(x)?)?,
        Function::Unique => {
            let mut kept: Vec<Value> = Vec::new();
            for item in list_of(x)? {
                if !kept.contains(item) {
                    kept.push(item.clone());
                }
            }
            Value::List(kept)
        }
        Function::Keys => {
            let entries = x.as_object().ok_or(Error::Type)?;
            texts(entries.keys().map(String::as_str))
        }
        Function::Get => {
            let entries = x.as_object().ok_or(Error::Type)?;
            entries.get(text_of(&args[1])?).unwrap_or(&args[2]).clone()
        }
        Function::Range => match int_of(x)? {
            10001.. => return Err(Error::Overflow),
            end => Value::List((0..end).map(Value::Int).collect()),
        },
        Function::Tokens => Value::Int(text::tokens(text_of(x)?)),
        Function::Clip => {
            let (all, limit) = (text_of(x)?, int_of(&args[1])?);
            Value::Text(text::clip(all, limit.max(0) as usize))
        }
        Function::If => unreachable!("evaluated without its arguments"),
    })
}

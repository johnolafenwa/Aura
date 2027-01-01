//! Values that are cheap to copy, and their canonical text.

use crate::bytes::find_special;
use std::cell::OnceCell;
use std::cmp::Ordering;
use std::ops::Deref;
use std::rc::Rc;

/// The name of an entry: one from this program or one from a script.
#[derive(Clone, Debug)]
pub enum Key {
    Fixed(&'static str),
    Shared(Rc<str>),
}

impl Deref for Key {
    type Target = str;

    fn deref(&self) -> &str {
        match self {
            Key::Fixed(text) => text,
            Key::Shared(text) => text,
        }
    }
}

/// A list. Its canonical text is kept once it was asked for.
#[derive(Debug, Default)]
pub struct List {
    pub items: Vec<Value>,
    shown: OnceCell<Box<str>>,
}

/// The entries of an object in the order of their keys.
#[derive(Debug, Default)]
pub struct Object {
    pub entries: Vec<(Key, Value)>,
    shown: OnceCell<Box<str>>,
}

impl Object {
    /// An object of entries that are in order.
    pub fn new(entries: Vec<(Key, Value)>) -> Object {
        Object {
            entries,
            shown: OnceCell::new(),
        }
    }

    pub fn find(&self, key: &str) -> Result<usize, usize> {
        if self.entries.len() <= 8 {
            for (at, (own, _)) in self.entries.iter().enumerate() {
                match (**own).cmp(key) {
                    Ordering::Less => {}
                    Ordering::Equal => return Ok(at),
                    Ordering::Greater => return Err(at),
                }
            }
            return Err(self.entries.len());
        }
        self.entries.binary_search_by(|(own, _)| (**own).cmp(key))
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.find(key).ok().map(|at| &self.entries[at].1)
    }
}

#[derive(Clone, Debug)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(Rc<str>),
    List(Rc<List>),
    Object(Rc<Object>),
}

impl Value {
    pub fn text(text: &str) -> Value {
        Value::Text(Rc::from(text))
    }

    /// An int from a size, which always fits.
    pub fn size(size: usize) -> Value {
        Value::Int(size as i64)
    }

    pub fn list(items: Vec<Value>) -> Value {
        Value::List(Rc::new(List {
            items,
            shown: OnceCell::new(),
        }))
    }

    pub fn as_text(&self) -> Option<&Rc<str>> {
        match self {
            Value::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_int(&self) -> Option<i64> {
        match self {
            Value::Int(int) => Some(*int),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(bool) => Some(*bool),
            _ => None,
        }
    }

    pub fn as_list(&self) -> Option<&[Value]> {
        match self {
            Value::List(list) => Some(&list.items),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&Object> {
        match self {
            Value::Object(object) => Some(object),
            _ => None,
        }
    }

    /// Canonical JSON text.
    pub fn canonical(&self) -> String {
        let mut out = Vec::new();
        self.write_canonical(&mut out);
        into_text(out)
    }

    /// Adds the canonical text, and keeps that of a list or object for the next time.
    pub fn write_kept(&self, out: &mut Vec<u8>) {
        let shown = match self {
            Value::List(list) => &list.shown,
            Value::Object(object) => &object.shown,
            _ => return self.write_canonical(out),
        };
        if shown.get().is_none() {
            let start = out.len();
            self.write_canonical(out);
            let text = std::str::from_utf8(&out[start..]).expect("canonical text is UTF-8");
            let _ = shown.set(text.into());
            return;
        }
        self.write_canonical(out);
    }

    /// Uses the canonical text, which is not copied if it is kept.
    pub fn with_canonical<T>(&self, use_text: impl FnOnce(&[u8]) -> T) -> T {
        let shown = match self {
            Value::List(list) => list.shown.get(),
            Value::Object(object) => object.shown.get(),
            _ => None,
        };
        match shown {
            Some(shown) => use_text(shown.as_bytes()),
            None => {
                let mut out = Vec::with_capacity(1024);
                self.write_kept(&mut out);
                use_text(&out)
            }
        }
    }

    /// Says what the canonical text of a list or object is.
    pub fn keep_canonical(&self, text: &str) {
        let shown = match self {
            Value::List(list) => &list.shown,
            Value::Object(object) => &object.shown,
            _ => return,
        };
        let _ = shown.set(text.into());
    }

    /// A text as it is, everything else in canonical text.
    pub fn write_display(&self, out: &mut Vec<u8>) {
        match self {
            Value::Text(text) => out.extend_from_slice(text.as_bytes()),
            other => other.write_canonical(out),
        }
    }

    pub fn display(&self) -> Rc<str> {
        match self {
            Value::Text(text) => Rc::clone(text),
            other => Rc::from(other.canonical()),
        }
    }

    pub fn write_canonical(&self, out: &mut Vec<u8>) {
        match self {
            Value::Null => out.extend_from_slice(b"null"),
            Value::Bool(true) => out.extend_from_slice(b"true"),
            Value::Bool(false) => out.extend_from_slice(b"false"),
            Value::Int(int) => write_int(*int, out),
            Value::Float(float) => write_float(*float, out),
            Value::Text(text) => write_text(text, out),
            Value::List(list) => {
                if let Some(shown) = list.shown.get() {
                    out.extend_from_slice(shown.as_bytes());
                    return;
                }
                out.push(b'[');
                for (index, item) in list.items.iter().enumerate() {
                    if index > 0 {
                        out.push(b',');
                    }
                    item.write_canonical(out);
                }
                out.push(b']');
            }
            Value::Object(object) => {
                if let Some(shown) = object.shown.get() {
                    out.extend_from_slice(shown.as_bytes());
                    return;
                }
                write_entries(&object.entries, out);
            }
        }
    }

    /// The order of two numbers or two texts, nothing for other pairs.
    pub fn compare(&self, other: &Value) -> Option<Ordering> {
        match (self, other) {
            (Value::Int(a), Value::Int(b)) => Some(a.cmp(b)),
            (Value::Int(a), Value::Float(b)) => (*a as f64).partial_cmp(b),
            (Value::Float(a), Value::Int(b)) => a.partial_cmp(&(*b as f64)),
            (Value::Float(a), Value::Float(b)) => a.partial_cmp(b),
            (Value::Text(a), Value::Text(b)) => Some(a.cmp(b)),
            _ => None,
        }
    }
}

/// An int equals a float when the nearest float to the int does.
impl PartialEq for Value {
    fn eq(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Null, Value::Null) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Int(int), Value::Float(float)) | (Value::Float(float), Value::Int(int)) => {
                *int as f64 == *float
            }
            (Value::Float(a), Value::Float(b)) => a == b,
            (Value::Text(a), Value::Text(b)) => a == b,
            (Value::List(a), Value::List(b)) => a.items == b.items,
            (Value::Object(a), Value::Object(b)) => {
                a.entries.len() == b.entries.len()
                    && std::iter::zip(&a.entries, &b.entries)
                        .all(|((key, value), (other, right))| **key == **other && value == right)
            }
            _ => false,
        }
    }
}

/// An object from entries whose keys are known in the source and in order.
pub fn object<const N: usize>(entries: [(&'static str, Value); N]) -> Value {
    debug_assert!(entries.windows(2).all(|pair| pair[0].0 < pair[1].0));
    let entries = entries.into_iter();
    Value::Object(Rc::new(Object::new(
        entries
            .map(|(key, value)| (Key::Fixed(key), value))
            .collect(),
    )))
}

pub fn write_entries(entries: &[(Key, Value)], out: &mut Vec<u8>) {
    out.push(b'{');
    for (index, (key, value)) in entries.iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        write_text(key, out);
        out.push(b':');
        value.write_canonical(out);
    }
    out.push(b'}');
}

pub fn into_text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).expect("only texts were added")
}

pub fn write_int(int: i64, out: &mut Vec<u8>) {
    out.extend_from_slice(itoa::Buffer::new().format(int).as_bytes());
}

pub fn write_text(text: &str, out: &mut Vec<u8>) {
    let mut rest = text.as_bytes();
    out.reserve(rest.len() + 2);
    out.push(b'"');
    loop {
        let plain = find_special(rest);
        out.extend_from_slice(&rest[..plain]);
        let Some(&byte) = rest.get(plain) else {
            break;
        };
        out.push(b'\\');
        match byte {
            b'"' | b'\\' => out.push(byte),
            b'\n' => out.push(b'n'),
            b'\r' => out.push(b'r'),
            b'\t' => out.push(b't'),
            _ => {
                let digits = b"0123456789abcdef";
                out.extend_from_slice(b"u00");
                out.push(digits[usize::from(byte >> 4)]);
                out.push(digits[usize::from(byte & 15)]);
            }
        }
        rest = &rest[plain + 1..];
    }
    out.push(b'"');
}

/// The float value for `x`: the nearest one with six digits after the point. Nothing on overflow.
pub fn number(x: f64) -> Option<f64> {
    if x.abs() < 1e6 {
        // Off by less than 0.001, so only near a tie the exact way is needed. The quotient of two
        // whole floats is the float nearest to it.
        let millionths = x * 1e6;
        let below = millionths.floor();
        let rest = millionths - below;
        if (rest - 0.5).abs() > 0.001 {
            let whole = if rest < 0.5 { below } else { below + 1.0 };
            return Some(whole / 1e6 + 0.0);
        }
    }
    if !x.is_finite() || x.abs() >= 1e15 {
        return None;
    }
    let rounded: f64 = format!("{x:.6}").parse().expect("the text of a float");
    // Takes the sign off a negative zero.
    Some(rounded + 0.0)
}

/// Adds the text of a float that `number` made.
fn write_float(x: f64, out: &mut Vec<u8>) {
    if x.abs() >= 1e9 {
        let mut text = format!("{x:.6}");
        let kept = text.trim_end_matches('0').len();
        text.truncate(kept);
        if text.ends_with('.') {
            text.push('0');
        }
        out.extend_from_slice(text.as_bytes());
        return;
    }
    let millionths = (x.abs() * 1e6).round() as u64;
    if x < 0.0 {
        out.push(b'-');
    }
    write_int((millionths / 1_000_000) as i64, out);
    out.push(b'.');
    let mut rest = millionths % 1_000_000;
    let mut unit = 100_000;
    loop {
        out.push(b'0' + (rest / unit) as u8);
        rest %= unit;
        unit /= 10;
        if rest == 0 {
            return;
        }
    }
}

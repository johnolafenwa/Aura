//! Parameters, the values of expressions, and how texts are written.

use crate::number::{real, real_text, units_text};
use std::borrow::Cow;
use std::cmp::Ordering;

/// A parameter.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Literal {
    Number(i64),
    Text(String),
    Bool(bool),
}

impl Literal {
    pub fn plain_text(&self) -> String {
        match self {
            Literal::Number(units) => units_text(*units),
            Literal::Text(text) => text.clone(),
            Literal::Bool(value) => value.to_string(),
        }
    }

    /// The same with a text as a script writes it.
    pub fn quoted_text(&self) -> String {
        match self {
            Literal::Text(text) => quoted(text),
            other => other.plain_text(),
        }
    }

    pub fn value(&self) -> Value<'_> {
        match self {
            Literal::Number(units) => Value::Real(real(*units)),
            Literal::Text(text) => Value::Text(Cow::Borrowed(text)),
            Literal::Bool(value) => Value::Bool(*value),
        }
    }
}

/// What an expression gives.
#[derive(Clone, Debug)]
pub enum Value<'a> {
    Missing,
    Real(f64),
    Text(Cow<'a, str>),
    Bool(bool),
}

impl<'a> Value<'a> {
    /// A real, or missing when it is not finite.
    pub fn finite(x: f64) -> Value<'a> {
        if x.is_finite() {
            Value::Real(x)
        } else {
            Value::Missing
        }
    }

    pub fn optional(x: Option<f64>) -> Value<'a> {
        x.map_or(Value::Missing, Value::Real)
    }

    pub fn text(text: &'a str) -> Value<'a> {
        Value::Text(Cow::Borrowed(text))
    }

    pub fn is_true(&self) -> bool {
        matches!(self, Value::Bool(true))
    }

    pub fn is_missing(&self) -> bool {
        matches!(self, Value::Missing)
    }

    /// The order of two values of one kind, nothing when one is missing.
    pub fn compare(&self, other: &Value<'_>) -> Option<Ordering> {
        match (self, other) {
            (Value::Real(a), Value::Real(b)) => a.partial_cmp(b),
            (Value::Text(a), Value::Text(b)) => Some(a.cmp(b)),
            (Value::Bool(a), Value::Bool(b)) => Some(a.cmp(b)),
            _ => None,
        }
    }

    pub fn equals(&self, other: &Value<'_>) -> bool {
        self.compare(other) == Some(Ordering::Equal)
    }

    /// Where a kind comes in `order`.
    fn rank(&self) -> u8 {
        match self {
            Value::Real(_) => 0,
            Value::Text(_) => 1,
            Value::Bool(_) => 2,
            Value::Missing => 3,
        }
    }

    /// The order that `order` uses. Missing values are last either way.
    pub fn sort_order(&self, other: &Value<'_>, descending: bool) -> Ordering {
        match (self.is_missing(), other.is_missing()) {
            (false, false) => {
                let order = self
                    .compare(other)
                    .unwrap_or_else(|| self.rank().cmp(&other.rank()));
                if descending {
                    order.reverse()
                } else {
                    order
                }
            }
            (a, b) => a.cmp(&b),
        }
    }

    /// The field of a table.
    pub fn cell(&self) -> Option<String> {
        match self {
            Value::Missing => None,
            Value::Real(x) => Some(real_text(*x)),
            Value::Text(text) => Some(text.to_string()),
            Value::Bool(value) => Some(value.to_string()),
        }
    }

    /// A key that is equal for equal values, also for missing ones.
    pub fn key(&self) -> Key {
        match self {
            Value::Missing => Key::Missing,
            // Adding zero makes one of the two zeros.
            Value::Real(x) => Key::Real((x + 0.0).to_bits()),
            Value::Text(text) => Key::Text(text.to_string()),
            Value::Bool(value) => Key::Bool(*value),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Missing,
    Real(u64),
    Text(String),
    Bool(bool),
}

/// A text in quotes, as a script writes it.
pub fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A text for SVG and HTML.
pub fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

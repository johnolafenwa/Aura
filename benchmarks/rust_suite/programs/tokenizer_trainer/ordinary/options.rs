//! The `key=value` options of a command.

use crate::error::{Error, Result};
use std::ops::RangeInclusive;

/// A number of 1 to 10 decimal digits.
pub fn decimal(text: &str) -> Option<u64> {
    if text.len() > 10 || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

pub struct Options {
    given: Vec<(String, String)>,
}

impl Options {
    /// Checks that each option is one of `known` and is given once.
    pub fn new(given: Vec<(String, String)>, known: &[&str]) -> Result<Self> {
        for (at, (key, _)) in given.iter().enumerate() {
            let is_known = known.iter().any(|name| name == key);
            let is_twice = given[..at].iter().any(|(earlier, _)| earlier == key);
            if !is_known || is_twice {
                return Err(Error::Option);
            }
        }
        Ok(Options { given })
    }

    /// The value of an option as text, when it is given.
    pub fn text(&self, name: &str) -> Option<&str> {
        self.given
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    pub fn number(&self, name: &str, default: u64, allowed: RangeInclusive<u64>) -> Result<u64> {
        match self.text(name) {
            None => Ok(default),
            Some(value) => decimal(value)
                .filter(|number| allowed.contains(number))
                .ok_or(Error::Option),
        }
    }

    pub fn flag(&self, name: &str) -> Result<bool> {
        match self.text(name) {
            None | Some("no") => Ok(false),
            Some("yes") => Ok(true),
            Some(_) => Err(Error::Option),
        }
    }
}

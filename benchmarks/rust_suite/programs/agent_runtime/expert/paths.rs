//! Paths in the workspace, patterns and permissions.

use crate::ast::{Agent, Demand};
use std::borrow::Cow;

/// The path without empty names, `.` and `..`, or nothing when it is bad.
pub fn normalize(path: &str) -> Option<Cow<'_, str>> {
    let bad = |byte: u8| byte < 32 || byte == b'\\';
    if path.is_empty() || path.starts_with('/') || path.bytes().any(bad) {
        return None;
    }
    if !path.split('/').any(|name| matches!(name, "" | "." | "..")) {
        return Some(Cow::Borrowed(path));
    }
    let mut names = Vec::new();
    for name in path.split('/') {
        match name {
            "" | "." => {}
            ".." => drop(names.pop()?),
            name => names.push(name),
        }
    }
    if names.is_empty() {
        return Some(Cow::Borrowed("."));
    }
    Some(Cow::Owned(names.join("/")))
}

/// A pattern, with the common forms told apart.
#[derive(Clone, Debug)]
pub enum Pattern {
    /// Bytes for themselves.
    Same(String),
    /// Bytes for themselves around one `*`, or one `**`, which also fits slashes.
    Around {
        start: String,
        end: String,
        any: bool,
    },
    Other(String),
}

impl Pattern {
    pub fn new(pattern: &str) -> Pattern {
        if !pattern.contains(['*', '?']) {
            return Pattern::Same(pattern.to_string());
        }
        let any = pattern.contains("**");
        match pattern.split_once(if any { "**" } else { "*" }) {
            Some((start, end)) if !start.contains(['*', '?']) && !end.contains(['*', '?']) => {
                Pattern::Around {
                    start: start.to_string(),
                    end: end.to_string(),
                    any,
                }
            }
            _ => Pattern::Other(pattern.to_string()),
        }
    }

    /// Whether the whole path fits.
    pub fn matches(&self, path: &str) -> bool {
        match self {
            Pattern::Same(text) => path == text,
            Pattern::Around { start, end, any } => path
                .strip_prefix(start.as_str())
                .and_then(|rest| rest.strip_suffix(end.as_str()))
                .is_some_and(|middle| *any || !middle.contains('/')),
            Pattern::Other(pattern) => matches_bytes(pattern.as_bytes(), path.as_bytes()),
        }
    }
}

fn matches_bytes(pattern: &[u8], path: &[u8]) -> bool {
    // fits[i] says whether the pattern so far fits the first i bytes of the path.
    let mut few = [false; 128];
    let mut many = Vec::new();
    let fits = if path.len() < few.len() {
        &mut few[..=path.len()]
    } else {
        many.resize(path.len() + 1, false);
        &mut many[..]
    };
    fits[0] = true;
    let mut at = 0;
    while at < pattern.len() {
        let any = pattern[at..].starts_with(b"**");
        if any || pattern[at] == b'*' {
            for i in 0..path.len() {
                fits[i + 1] |= fits[i] && (any || path[i] != b'/');
            }
        } else {
            for i in (0..path.len()).rev() {
                let same = if pattern[at] == b'?' {
                    path[i] != b'/'
                } else {
                    path[i] == pattern[at]
                };
                fits[i + 1] = fits[i] && same;
            }
            fits[0] = false;
        }
        at += if any { 2 } else { 1 };
    }
    fits[path.len()]
}

/// Whether the first rule of the agent that fits allows it.
pub fn allows(agent: &Agent, kind: Demand, path: &str) -> bool {
    agent
        .rules
        .iter()
        .find(|rule| rule.kind == kind && rule.pattern.matches(path))
        .is_some_and(|rule| rule.allow)
}

//! Paths in the workspace, patterns and permissions.

use crate::ast::{Agent, Demand};

/// The path without empty names, `.` and `..`, or nothing when it is bad.
pub fn normalize(path: &str) -> Option<String> {
    let bad = |byte: u8| byte < 32 || byte == b'\\';
    if path.is_empty() || path.starts_with('/') || path.bytes().any(bad) {
        return None;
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
        return Some(".".to_string());
    }
    Some(names.join("/"))
}

/// Whether the whole path fits the pattern.
pub fn matches(pattern: &str, path: &str) -> bool {
    matches_bytes(pattern.as_bytes(), path.as_bytes())
}

fn matches_bytes(pattern: &[u8], path: &[u8]) -> bool {
    // fits[i] says whether the pattern so far fits the first i bytes of the path.
    let mut fits = vec![false; path.len() + 1];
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
        .find(|rule| rule.kind == kind && matches(&rule.pattern, path))
        .is_some_and(|rule| rule.allow)
}

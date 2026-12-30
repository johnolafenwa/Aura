//! On ASCII input, a nonempty run of a character class and an optional
//! trailing run need no general search automaton. Ask the same syntax
//! library as regex for the class, including case folding, Unicode
//! categories and set operations. Group contents are immaterial only
//! when the caller asks for whole match spans.

use regex_syntax::hir::{Class, Hir, HirKind};
use std::cell::OnceCell;
use std::ops::{Deref, Range};

pub(super) struct Program {
    regex: regex::Regex,
    plan: OnceCell<Option<Plan>>,
}

impl Deref for Program {
    type Target = regex::Regex;

    fn deref(&self) -> &Self::Target {
        &self.regex
    }
}

impl Program {
    pub(super) fn new(regex: regex::Regex) -> Self {
        Self {
            regex,
            plan: OnceCell::new(),
        }
    }

    pub(super) fn count_in(&self, text: &str) -> usize {
        self.runs(text)
            .map_or_else(|| self.regex.find_iter(text).count(), Iterator::count)
    }

    pub(super) fn runs<'a>(&'a self, text: &'a str) -> Option<Runs<'a>> {
        if crate::builtin_limit::active() {
            return None;
        }
        let plan = self
            .plan
            .get_or_init(|| Plan::compile(self.regex.as_str()))
            .as_ref()?;
        text.is_ascii().then_some(Runs {
            plan,
            text: text.as_bytes(),
            pos: 0,
        })
    }
}

struct Plan {
    first: Atom,
    tail: Option<Atom>,
}

fn ungroup(mut part: &Hir) -> &Hir {
    while let HirKind::Capture(capture) = part.kind() {
        part = &capture.sub;
    }
    part
}

impl Plan {
    fn compile(pattern: &str) -> Option<Self> {
        // Bound the extra parsing work. Only a few atoms can qualify.
        if pattern.len() > 256 {
            return None;
        }
        let hir = regex_syntax::parse(pattern).ok()?;
        let (first, tail) = match ungroup(&hir).kind() {
            HirKind::Concat(parts) => {
                let [first, tail] = parts.as_slice() else {
                    return None;
                };
                let tail = Atom::compile(tail)?;
                if tail.min != 0 {
                    return None;
                }
                (first, Some(tail))
            }
            _ => (&hir, None),
        };
        let first = Atom::compile(first)?;
        // A successful scan consumes input. An empty match has distinct
        // iteration rules, which stay with the general implementation.
        (first.min > 0).then_some(Self { first, tail })
    }
}

struct Atom {
    members: [bool; 128],
    min: usize,
    max: usize,
}

impl Atom {
    fn compile(part: &Hir) -> Option<Self> {
        let (atom, min, max) = match ungroup(part).kind() {
            HirKind::Repetition(r) if r.greedy => (
                ungroup(&r.sub),
                r.min as usize,
                r.max.map_or(usize::MAX, |n| n as usize),
            ),
            _ => (ungroup(part), 1, 1),
        };
        let mut members = [false; 128];
        match atom.kind() {
            HirKind::Literal(lit) if lit.0.len() == 1 && lit.0[0].is_ascii() => {
                members[lit.0[0] as usize] = true;
            }
            HirKind::Class(Class::Unicode(class)) => {
                for range in class.ranges() {
                    if !range.start().is_ascii() {
                        break;
                    }
                    members[range.start() as usize..=(range.end() as usize).min(127)].fill(true);
                }
            }
            HirKind::Class(Class::Bytes(class)) => {
                for range in class.ranges() {
                    if !range.start().is_ascii() {
                        break;
                    }
                    members[range.start() as usize..=(range.end() as usize).min(127)].fill(true);
                }
            }
            _ => return None,
        }
        Some(Self { members, min, max })
    }

    #[inline]
    fn end(&self, text: &[u8], start: usize) -> usize {
        let mut pos = start;
        let stop = text.len().min(start.saturating_add(self.max));
        while pos < stop && self.members[text[pos] as usize] {
            pos += 1;
        }
        pos
    }
}

pub(super) struct Runs<'a> {
    plan: &'a Plan,
    text: &'a [u8],
    pos: usize,
}

impl Iterator for Runs<'_> {
    type Item = Range<usize>;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let head = &self.plan.first;
        while self.pos < self.text.len() {
            let start = self.pos;
            self.pos = head.end(self.text, start);
            if self.pos - start < head.min {
                // A shorter suffix cannot match either. Skip the first
                // byte outside the run, if any.
                self.pos += 1;
                continue;
            }
            // The tail accepts an empty match, so the greedy first run
            // never has to give a byte back, even on overlapping sets.
            if let Some(tail) = &self.plan.tail {
                self.pos = tail.end(self.text, self.pos);
            }
            return Some(start..self.pos);
        }
        None
    }
}

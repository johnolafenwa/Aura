//! On ASCII input, a nonempty run of a character class and an optional
//! trailing run need no general search automaton. Ask the same syntax
//! library as regex for the class, including case folding, Unicode
//! categories and set operations. Group contents are immaterial only
//! when the caller asks for whole match spans. For runs separated by
//! fixed literals, a second plan keeps the spans of whole-run groups.

use regex_syntax::hir::{Class, Hir, HirKind};
use std::cell::OnceCell;
use std::ops::{Deref, Range};

pub(super) struct Program {
    regex: regex::Regex,
    plan: OnceCell<Option<Plan>>,
    captures: OnceCell<Option<CapturePlan>>,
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
            captures: OnceCell::new(),
        }
    }

    pub(super) fn count_in(&self, text: &str) -> usize {
        self.runs(text)
            .map_or_else(|| self.regex.find_iter(text).count(), Iterator::count)
    }

    pub(super) fn capture_runs<'r, 't>(&'r self, text: &'t str) -> Option<CaptureRuns<'r, 't>> {
        if crate::builtin_limit::active() {
            return None;
        }
        let plan = self
            .captures
            .get_or_init(|| CapturePlan::compile(&self.regex))
            .as_ref()?;
        text.is_ascii()
            .then_some(CaptureRuns { plan, text, pos: 0 })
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

/// Restrict the number of fields so the offsets fit on the stack.
const MAX_FIELDS: usize = 8;

struct Field {
    atom: Atom,
    captured: bool,
    after: Box<[u8]>,
}

/// Nonempty greedy runs, with literal separators and an optional literal
/// suffix. For example, `([a-z]+)=(\d+)` or `(\d+)-(\d+)-(\d+)`.
struct CapturePlan {
    fields: Vec<Field>,
    marker: u8,
}

impl CapturePlan {
    fn compile(regex: &regex::Regex) -> Option<Self> {
        if regex.as_str().len() > 256 {
            return None;
        }
        let hir = regex_syntax::parse(regex.as_str()).ok()?;
        let HirKind::Concat(parts) = hir.kind() else {
            return None;
        };
        let mut fields = Vec::new();
        let mut groups = 1;
        for pair in parts.chunks(2) {
            let captured = matches!(pair[0].kind(), HirKind::Capture(_));
            groups += usize::from(captured);
            let atom = Atom::compile(&pair[0])?;
            if atom.min == 0 || atom.max != usize::MAX || fields.len() == MAX_FIELDS {
                return None;
            }
            let after = match pair.get(1).map(Hir::kind) {
                None => Box::default(),
                // The run can never swallow the first byte of the
                // separator, so the greedy end cannot require backtracking.
                Some(HirKind::Literal(lit))
                    if lit.0.is_ascii() && !atom.members[*lit.0.first()? as usize] =>
                {
                    lit.0.clone()
                }
                _ => return None,
            };
            fields.push(Field {
                atom,
                captured,
                after,
            });
        }
        // Count all groups, including any nested in a repeated atom.
        // Only a capture around an entire run has the span we computed.
        if groups != regex.captures_len() || fields.len() < 2 {
            return None;
        }
        let marker = fields[0].after[0];
        // Failed candidates may rescan fields. No run can cross the
        // next marker, bounding the work per byte by the field count.
        if fields.iter().any(|f| f.atom.members[marker as usize]) {
            return None;
        }
        Some(Self { fields, marker })
    }
}

pub(super) struct CaptureRuns<'r, 't> {
    plan: &'r CapturePlan,
    text: &'t str,
    pos: usize,
}

pub(super) struct Captured<'t> {
    text: &'t str,
    offsets: [(usize, usize); MAX_FIELDS + 1],
    count: usize,
}

impl<'t> Captured<'t> {
    pub(super) fn range(&self) -> Range<usize> {
        let (start, end) = self.offsets[0];
        start..end
    }
    pub(super) fn len(&self) -> usize {
        self.count
    }
    pub(super) fn get(&self, index: usize) -> Option<&'t str> {
        let &(start, end) = self.offsets[..self.count].get(index)?;
        Some(&self.text[start..end])
    }
}

impl<'t> Iterator for CaptureRuns<'_, 't> {
    type Item = Captured<'t>;

    fn next(&mut self) -> Option<Self::Item> {
        let bytes = self.text.as_bytes();
        let first = &self.plan.fields[0].atom;
        'search: loop {
            let marker = self.pos + memchr::memchr(self.plan.marker, &bytes[self.pos..])?;
            // Only the longest run immediately before the separator can
            // win. A shorter suffix starts later and has the same tail.
            let mut start = marker;
            while start > self.pos && first.members[bytes[start - 1] as usize] {
                start -= 1;
            }
            self.pos = marker + 1;
            if marker - start < first.min {
                continue;
            }
            let mut offsets = [(0, 0); MAX_FIELDS + 1];
            let mut count = 1;
            let mut at = start;
            for (i, field) in self.plan.fields.iter().enumerate() {
                let end = if i == 0 {
                    marker
                } else {
                    field.atom.end(bytes, at)
                };
                if end - at < field.atom.min || !bytes[end..].starts_with(&field.after) {
                    continue 'search;
                }
                if field.captured {
                    offsets[count] = (at, end);
                    count += 1;
                }
                at = end + field.after.len();
            }
            offsets[0] = (start, at);
            self.pos = at;
            return Some(Captured {
                text: self.text,
                offsets,
                count,
            });
        }
    }
}

//! Patches: reading them and working out what they make of a file.

use crate::paths::normalize;
use crate::text::lines;
use crate::value::{object, Value};
use crate::workspace::{Failure, Fault, Mode, Page, Workspace};
use std::borrow::Cow;

/// How far from its place the old lines of a hunk are searched.
const FARTHEST: i64 = 100;

pub struct Patch<'a> {
    pub files: Vec<FilePatch<'a>>,
}

pub struct FilePatch<'a> {
    pub path: Cow<'a, str>,
    has_old: bool,
    has_new: bool,
    hunks: Vec<Hunk<'a>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Change {
    Keep,
    Remove,
    Add,
}

struct Hunk<'a> {
    old_start: i64,
    old_count: i64,
    lines: Vec<(Change, &'a str)>,
}

impl Hunk<'_> {
    fn count(&self, change: Change) -> usize {
        self.lines.iter().filter(|(c, _)| *c == change).count()
    }
}

/// Reads one or more numbers of a hunk's line: `A` or `A,B`, with `B` being 1 when left out.
fn read_span(text: &str) -> Option<(i64, i64, &str)> {
    let (start, rest) = read_number(text)?;
    match rest.strip_prefix(',') {
        Some(rest) => {
            let (count, rest) = read_number(rest)?;
            Some((start, count, rest))
        }
        None => Some((start, 1, rest)),
    }
}

fn read_number(text: &str) -> Option<(i64, &str)> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 9 {
        return None;
    }
    Some((text[..digits].parse().ok()?, &text[digits..]))
}

/// The start and count of old lines and the count of new ones.
fn read_hunk_line(line: &str) -> Option<(i64, i64, i64)> {
    let (old_start, old_count, rest) = read_span(line.strip_prefix("@@ -")?)?;
    let (_, new_count, rest) = read_span(rest.strip_prefix(" +")?)?;
    rest.strip_prefix(" @@")?;
    (old_count > 0 || new_count > 0).then_some((old_start, old_count, new_count))
}

/// The name without its `a/` or `b/`, nothing for `/dev/null`.
fn read_name<'a>(name: &'a str, side: &str) -> Option<&'a str> {
    if name == "/dev/null" {
        return None;
    }
    Some(name.strip_prefix(side).unwrap_or(name))
}

impl<'a> Patch<'a> {
    pub fn read(text: &'a str) -> Result<Patch<'a>, Failure> {
        let all: Vec<&str> = lines(text).collect();
        let fault = |at: usize| Failure::new("patch", format!("line {}", at + 1));
        let mut files: Vec<FilePatch> = Vec::new();
        let mut at = 0;
        while at < all.len() || files.is_empty() {
            let old = all.get(at).and_then(|line| line.strip_prefix("--- "));
            let old = read_name(old.ok_or_else(|| fault(at))?, "a/");
            at += 1;
            let new = all.get(at).and_then(|line| line.strip_prefix("+++ "));
            let new = read_name(new.ok_or_else(|| fault(at))?, "b/");
            let name = match (old, new) {
                (Some(old), Some(new)) if old != new => return Err(fault(at)),
                (Some(name), _) | (None, Some(name)) => name,
                (None, None) => return Err(fault(at)),
            };
            let path = normalize(name).ok_or_else(|| Failure::new("path", name))?;
            if files.iter().any(|file| file.path == path) {
                return Err(fault(at));
            }
            at += 1;
            let mut hunks = Vec::new();
            while hunks.is_empty() || all.get(at).is_some_and(|line| line.starts_with("@@")) {
                hunks.push(read_hunk(&all, &mut at).ok_or_else(|| fault(at))?);
            }
            files.push(FilePatch {
                path,
                has_old: old.is_some(),
                has_new: new.is_some(),
                hunks,
            });
        }
        Ok(Patch { files })
    }

    pub fn hunks(&self) -> usize {
        self.files.iter().map(|file| file.hunks.len()).sum()
    }

    /// Works out all files, then writes them.
    pub fn apply(&self, workspace: &mut Workspace) -> Result<Value, Fault> {
        let mut moved = 0;
        let mut texts = Vec::new();
        for file in &self.files {
            texts.push(file.apply(workspace, &mut moved)?);
        }
        let mut files = Vec::new();
        for (file, text) in self.files.iter().zip(texts) {
            if file.has_new {
                workspace.write(&file.path, &text, Mode::Replace)?;
            } else {
                workspace.remove(&file.path)?;
            }
            files.push(object([
                ("added", Value::size(file.count(Change::Add))),
                ("path", Value::text(&file.path)),
                ("removed", Value::size(file.count(Change::Remove))),
            ]));
        }
        Ok(object([
            ("files", Value::list(files)),
            ("moved", Value::Int(moved)),
        ]))
    }
}

/// Reads a hunk. On a fault `at` is the line that does not fit.
fn read_hunk<'a>(all: &[&'a str], at: &mut usize) -> Option<Hunk<'a>> {
    let (old_start, old_count, new_count) = read_hunk_line(all.get(*at)?)?;
    *at += 1;
    let (mut old_left, mut new_left) = (old_count, new_count);
    let mut lines = Vec::new();
    loop {
        let line = all.get(*at).copied();
        if line.is_some_and(|line| line.starts_with('\\')) {
            *at += 1;
            continue;
        }
        if old_left == 0 && new_left == 0 {
            return Some(Hunk {
                old_start,
                old_count,
                lines,
            });
        }
        let line = line?;
        let change = match line.bytes().next()? {
            b' ' => Change::Keep,
            b'-' => Change::Remove,
            b'+' => Change::Add,
            _ => return None,
        };
        old_left -= i64::from(change != Change::Add);
        new_left -= i64::from(change != Change::Remove);
        if old_left < 0 || new_left < 0 {
            return None;
        }
        lines.push((change, &line[1..]));
        *at += 1;
    }
}

impl FilePatch<'_> {
    fn count(&self, change: Change) -> usize {
        self.hunks.iter().map(|hunk| hunk.count(change)).sum()
    }

    /// The new text of the file. Adds the distances of its hunks to `moved`.
    fn apply(&self, workspace: &Workspace, moved: &mut i64) -> Result<String, Fault> {
        let conflict = |detail: String| Err(Failure::new("conflict", detail).into());
        let empty = Page::default();
        let page = if self.has_old {
            workspace.page(&self.path)?
        } else {
            if workspace.exists(&self.path) {
                return Err(Failure::new("exists", &*self.path).into());
            }
            if !workspace.has_room(&self.path) {
                return Err(Failure::new("not_a_file", &*self.path).into());
            }
            &empty
        };
        // Each line has an end in `new`, until the last one loses it.
        let mut new = String::with_capacity(page.text().len() + 1024);
        let mut done = 0;
        let mut drift = 0;
        for (index, hunk) in self.hunks.iter().enumerate() {
            let first = hunk.old_start - i64::from(hunk.old_count > 0);
            let expected = first + drift;
            let Some(place) = find_place(page, hunk, expected, done) else {
                return conflict(format!("{} hunk {}", self.path, index + 1));
            };
            drift += place as i64 - expected;
            *moved += (place as i64 - expected).abs();
            add_lines(page.span(done, place), &mut new);
            for (change, line) in &hunk.lines {
                if *change != Change::Remove {
                    new.push_str(line);
                    new.push('\n');
                }
            }
            done = place + hunk.old_count as usize;
        }
        add_lines(page.span(done, page.lines()), &mut new);
        if !self.has_new && !new.is_empty() {
            return conflict(self.path.to_string());
        }
        if !page.text().is_empty() && !page.text().ends_with('\n') {
            new.pop();
        }
        Ok(new)
    }
}

/// Adds whole lines. The last one gets an end if it has none.
fn add_lines(lines: &str, new: &mut String) {
    new.push_str(lines);
    if !lines.is_empty() && !lines.ends_with('\n') {
        new.push('\n');
    }
}

/// The place nearest to the expected line, not before `first`, where the old lines of a hunk are.
fn find_place(page: &Page, hunk: &Hunk, expected: i64, first: usize) -> Option<usize> {
    let last = page.lines().checked_sub(hunk.old_count as usize)?;
    let old = || {
        hunk.lines
            .iter()
            .filter(|(change, _)| *change != Change::Add)
    };
    let fits = |place: usize| {
        old()
            .enumerate()
            .all(|(index, (_, line))| page.line(place + index) == *line)
    };
    (0..=FARTHEST)
        .flat_map(|distance| [expected - distance, expected + distance])
        .filter_map(|place| usize::try_from(place).ok())
        .find(|&place| place >= first && place <= last && fits(place))
}

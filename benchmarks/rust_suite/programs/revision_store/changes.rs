use crate::{store::*, Tree};
use std::collections::BTreeSet;

pub fn merge(base: &str, left: &str, right: &str) -> Option<String> {
    let a: Vec<_> = base.split('|').collect();
    let b: Vec<_> = left.split('|').collect();
    let c: Vec<_> = right.split('|').collect();
    if a.len() != b.len() || a.len() != c.len() {
        return None;
    }
    let mut output = Vec::new();
    for i in 0..a.len() {
        if b[i] == c[i] || c[i] == a[i] {
            output.push(b[i])
        } else if b[i] == a[i] {
            output.push(c[i])
        } else {
            return None;
        }
    }
    Some(output.join("|"))
}

pub fn lines<'a>(db: &'a Repo, tree: &Tree, path: &str) -> Vec<&'a str> {
    tree.get(path)
        .map(|&id| db.blobs[id].split('|').collect())
        .unwrap_or_default()
}

pub struct Edit<'a> {
    kind: char,
    text: &'a str,
}
fn align<'a>(a: &[&'a str], b: &[&'a str]) -> Vec<Edit<'a>> {
    let mut length = vec![vec![0; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            length[i][j] = if a[i] == b[j] {
                length[i + 1][j + 1] + 1
            } else {
                length[i + 1][j].max(length[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = vec![];
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            out.push(Edit {
                kind: '=',
                text: a[i],
            });
            i += 1;
            j += 1;
        } else if i < a.len() && length[i + 1][j] == length[i][j] {
            out.push(Edit {
                kind: '-',
                text: a[i],
            });
            i += 1;
        } else {
            out.push(Edit {
                kind: '+',
                text: b[j],
            });
            j += 1;
        }
    }
    out
}
#[derive(Default, Clone, Copy)]
pub struct Diff {
    pub files: usize,
    pub added: usize,
    pub removed: usize,
}
impl Diff {
    pub fn summary(self) -> String {
        format!(
            "files={} added={} removed={}",
            self.files, self.added, self.removed
        )
    }
    pub fn add(&mut self, change: Diff) {
        self.files += change.files;
        self.added += change.added;
        self.removed += change.removed;
    }
}
pub fn file(db: &Repo, a: &Tree, b: &Tree, path: &str) -> Diff {
    if a.get(path) == b.get(path) {
        return Diff::default();
    }
    let mut diff = Diff {
        files: 1,
        ..Default::default()
    };
    for edit in align(&lines(db, a, path), &lines(db, b, path)) {
        match edit.kind {
            '+' => diff.added += 1,
            '-' => diff.removed += 1,
            _ => {}
        }
    }
    diff
}
pub fn diff(db: &Repo, a: &Tree, b: &Tree) -> Diff {
    let mut total = Diff::default();
    for p in paths([a, b]) {
        total.add(file(db, a, b, p))
    }
    total
}
pub fn patch(db: &Repo, a: &Tree, b: &Tree, key: &str) -> String {
    csv(align(&lines(db, a, key), &lines(db, b, key))
        .into_iter()
        .map(|e| format!("{}{}", e.kind, e.text)))
}
pub fn blame(db: &Repo, mut id: usize, key: &str) -> Answer<String> {
    if !db.commits[id].tree.contains_key(key) {
        return Err("missing");
    }
    let mut ids = vec![];
    while id != 0 && db.commits[id].tree.contains_key(key) {
        ids.push(id);
        id = db.commits[id].first;
    }
    let mut attribution = Vec::new();
    let mut old = vec![];
    for id in ids.into_iter().rev() {
        let current = lines(db, &db.commits[id].tree, key);
        let mut previous = attribution.into_iter();
        attribution = vec![];
        for edit in align(&old, &current) {
            match edit.kind {
                '=' => attribution.push(previous.next().unwrap()),
                '-' => {
                    previous.next();
                }
                _ => attribution.push(id),
            }
        }
        old = current;
    }
    Ok(csv(attribution))
}
#[derive(Default)]
struct Hunk {
    old: usize,
    new: usize,
    added: usize,
    removed: usize,
}
fn hunks<'a>(db: &'a Repo, key: &str) -> Answer<(Vec<Hunk>, Vec<Edit<'a>>)> {
    let old = lines(db, &db.index, key);
    let new = lines(db, &db.work, key);
    if old.is_empty() && new.is_empty() {
        return Err("missing");
    }
    let edits = align(&old, &new);
    let (mut i, mut j) = (0, 0);
    let mut groups = vec![];
    let mut changed = false;
    for edit in &edits {
        if edit.kind == '=' {
            changed = false;
            i += 1;
            j += 1;
            continue;
        }
        if !changed {
            groups.push(Hunk {
                old: i,
                new: j,
                ..Default::default()
            });
            changed = true
        }
        let last = groups.last_mut().unwrap();
        if edit.kind == '+' {
            last.added += 1;
            j += 1
        } else {
            last.removed += 1;
            i += 1
        }
    }
    Ok((groups, edits))
}
pub fn describe(db: &Repo, p: &str) -> Answer<String> {
    let (groups, _) = hunks(db, p)?;
    Ok(csv(groups.into_iter().enumerate().map(|(i, h)| {
        format!("{}:{}-{}:{}+{}", i + 1, h.old, h.removed, h.new, h.added)
    })))
}
fn install(db: &mut Repo, key: &str, parts: Vec<String>, staged: bool) -> Answer<()> {
    if parts.len() > 256 {
        return Err("range");
    }
    let blob = if parts.is_empty() {
        None
    } else {
        Some(db.intern(&parts.join("|")))
    };
    replace(if staged { &mut db.index } else { &mut db.work }, key, blob);
    Ok(())
}
pub fn select(db: &mut Repo, key: &str, numbers: &str, staged: bool) -> Answer<()> {
    let (groups, edits) = hunks(db, key)?;
    let mut selected = BTreeSet::new();
    for token in numbers.split(',') {
        let n = numeric(token)?;
        if n == 0 || n > groups.len() || !selected.insert(n) {
            return Err("range");
        }
    }
    let mut out = vec![];
    let mut group = 0;
    let mut changed = false;
    for edit in edits {
        if edit.kind == '=' {
            changed = false;
            out.push(edit.text.to_owned());
            continue;
        }
        if !changed {
            group += 1;
            changed = true
        }
        let new = selected.contains(&group) == staged;
        if (edit.kind == '+') == new {
            out.push(edit.text.to_owned())
        }
    }
    install(db, key, out, staged)
}
pub fn apply(db: &mut Repo, key: &str, patch: &str, reverse: bool) -> Answer<()> {
    let original = lines(db, &db.work, key);
    let mut input = original.iter();
    let mut after = vec![];
    if patch != "-" {
        for item in patch.split(',') {
            let (kind, value) = item.split_at_checked(1).ok_or("patch")?;
            if !matches!(kind, "+" | "-" | "=") || !valid_word(value) {
                return Err("patch");
            }
            if kind == "=" || (kind == "+") == reverse {
                if input.next().copied() != Some(value) {
                    return Err("context");
                }
            }
            if kind == "=" || (kind == "+") != reverse {
                after.push(value.to_string())
            }
        }
    }
    if input.next().is_some() {
        return Err("context");
    }
    install(db, key, after, false)
}

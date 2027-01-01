use crate::{
    changes::{self, Diff},
    store::*,
    Tree,
};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
};

pub fn chain(db: &Repo, start: usize) -> impl Iterator<Item = usize> + '_ {
    std::iter::successors(Some(start), move |&id| {
        (id != 0).then(|| db.commits[id].first)
    })
    .take_while(|id| *id != 0)
}
pub fn inspect(db: &Repo, id: usize) -> String {
    let c = &db.commits[id];
    let parents = if id == 0 {
        "-".into()
    } else {
        csv(c.parents())
    };
    let diff = changes::diff(db, &db.commits[c.first].tree, &c.tree);
    format!("{id} {} parents={parents} {}", c.message, diff.summary())
}
pub fn bisect(db: &Repo, good: usize, bad: usize, p: &str) -> Answer<usize> {
    let target = db.commits[bad].tree.get(p);
    if db.commits[good].tree.get(p) == target {
        return Err("range");
    }
    let mut id = bad;
    let mut steps = Vec::new();
    while id != good {
        if id == 0 {
            return Err("range");
        }
        steps.push(id);
        id = db.commits[id].first;
    }
    steps.reverse();
    let n = steps.partition_point(|&i| db.commits[i].tree.get(p) != target);
    Ok(steps[n])
}
pub fn renames(a: &Tree, b: &Tree) -> String {
    let mut fresh = BTreeMap::new();
    for (p, id) in b {
        if !a.contains_key(p) {
            fresh.entry(id).or_insert_with(BTreeSet::new).insert(p);
        }
    }
    let mut pairs = vec![];
    for (p, id) in a {
        if b.contains_key(p) {
            continue;
        }
        if let Some(dest) = fresh.get_mut(id).and_then(|s| s.pop_first()) {
            pairs.push(format!("{p}:{dest}"))
        }
    }
    csv(pairs)
}
pub fn stats(db: &Repo, start: usize) -> String {
    let ids = db.ancestors([start]);
    let mut names = BTreeSet::new();
    let mut blobs = BTreeSet::new();
    let mut merges = 0;
    for &id in &ids {
        let c = &db.commits[id];
        merges += c.second.is_some() as usize;
        names.extend(c.tree.keys());
        blobs.extend(c.tree.values().copied());
    }
    let lines = blobs
        .iter()
        .map(|&n| db.blobs[n].split('|').count())
        .sum::<usize>();
    format!(
        "commits={} merges={merges} paths={} blobs={} lines={lines}",
        ids.len() - 1,
        names.len(),
        blobs.len()
    )
}
pub fn size(db: &Repo, t: &Tree, prefix: &str) -> String {
    let mut blobs = BTreeSet::new();
    let (mut count, mut lines, mut bytes) = (0, 0, 0);
    for (p, &id) in t {
        if prefix != "*" && !p.starts_with(prefix) {
            continue;
        }
        count += 1;
        blobs.insert(id);
        lines += db.blobs[id].split('|').count();
        bytes += db.blobs[id].len();
    }
    format!(
        "files={count} blobs={} lines={lines} bytes={bytes}",
        blobs.len()
    )
}
pub fn duplicates(t: &Tree) -> String {
    let mut by_id = BTreeMap::new();
    for (p, id) in t {
        by_id.entry(id).or_insert_with(Vec::new).push(p.as_str())
    }
    let mut groups: Vec<_> = by_id.into_values().filter(|g| g.len() > 1).collect();
    groups.sort_by_key(|g| g[0]);
    csv(groups.into_iter().map(|g| g.join("=")))
}
pub fn directory(db: &Repo, t: &Tree, dir: &str) -> Answer<String> {
    let prefix = if dir == "*" {
        String::new()
    } else {
        format!("{}/", path(dir)?)
    };
    let mut sizes = BTreeMap::new();
    for (name, &id) in t {
        let Some(relative) = name.strip_prefix(&prefix) else {
            continue;
        };
        let entry = if let Some(i) = relative.find('/') {
            &relative[..=i]
        } else {
            relative
        };
        let (count, total) = sizes.entry(entry).or_insert((0, 0usize));
        *count += 1;
        *total += db.blobs[id].len();
    }
    Ok(csv(sizes.into_iter().map(|(key, (count, total))| {
        if key.ends_with('/') {
            format!("{key}:{count}:{total}")
        } else {
            format!("{key}:{total}")
        }
    })))
}
pub fn churn(db: &Repo, start: usize, prefix: &str, n: usize) -> String {
    let mut changed: BTreeMap<&str, Diff> = BTreeMap::new();
    for id in chain(db, start).take(n) {
        let commit = &db.commits[id];
        let a = &db.commits[commit.first].tree;
        let b = &commit.tree;
        for p in paths([a, b]) {
            if (prefix == "*" || p.starts_with(prefix)) && a.get(p) != b.get(p) {
                changed
                    .entry(p)
                    .or_default()
                    .add(changes::file(db, a, b, p));
            }
        }
    }
    let mut rows: Vec<_> = changed.into_iter().collect();
    rows.sort_by_key(|&(p, d)| (Reverse(d.added + d.removed), p));
    csv(rows
        .into_iter()
        .map(|(p, d)| format!("{p}:{}:{}:{}", d.files, d.added, d.removed)))
}

enum Predicate<'s> {
    And(Box<Self>, Box<Self>),
    Or(Box<Self>, Box<Self>),
    Not(Box<Self>),
    Flag(&'s str),
    Compare(&'s str, u8, usize),
    Text(&'s str, &'s str),
}
impl Predicate<'_> {
    fn accepts(&self, db: &Repo, id: usize, cache: &mut Option<Diff>) -> bool {
        let c = &db.commits[id];
        let parent = &db.commits[c.first].tree;
        match self {
            Self::And(a, b) => a.accepts(db, id, cache) && b.accepts(db, id, cache),
            Self::Or(a, b) => a.accepts(db, id, cache) || b.accepts(db, id, cache),
            Self::Not(q) => !q.accepts(db, id, cache),
            Self::Flag(f) => match *f {
                "all" => true,
                "tip" => db.branches.values().any(|&v| v == id),
                "merge" => c.second.is_some(),
                _ => db.tags.values().any(|&v| v == id),
            },
            Self::Compare(field, operator, expected) => {
                let actual = if *field == "id" {
                    id
                } else {
                    let diff = cache.get_or_insert_with(|| changes::diff(db, parent, &c.tree));
                    match *field {
                        "files" => diff.files,
                        "added" => diff.added,
                        _ => diff.removed,
                    }
                };
                match operator {
                    b'=' => actual == *expected,
                    b'<' => actual < *expected,
                    _ => actual > *expected,
                }
            }
            Self::Text(field, value) => match *field {
                "message" => c.message.contains(value),
                "path" => c.tree.get(*value) != parent.get(*value),
                _ => c.tree.values().any(|&blob| db.blobs[blob].contains(value)),
            },
        }
    }
}
struct Parser<'s>(&'s str);
impl<'s> Parser<'s> {
    fn take(&mut self, c: char) -> bool {
        if let Some(rest) = self.0.strip_prefix(c) {
            self.0 = rest;
            true
        } else {
            false
        }
    }
    fn parse(&mut self) -> Answer<Predicate<'s>> {
        let mut a = self.term()?;
        while self.take('+') {
            a = Predicate::Or(Box::new(a), Box::new(self.term()?))
        }
        Ok(a)
    }
    fn term(&mut self) -> Answer<Predicate<'s>> {
        let mut a = self.factor()?;
        while self.take('&') {
            a = Predicate::And(Box::new(a), Box::new(self.factor()?))
        }
        Ok(a)
    }
    fn factor(&mut self) -> Answer<Predicate<'s>> {
        if self.take('!') {
            return Ok(Predicate::Not(Box::new(self.factor()?)));
        }
        if self.take('(') {
            let test = self.parse()?;
            if !self.take(')') {
                return Err("filter");
            }
            return Ok(test);
        }
        let end = self.0.find(['+', '&', ')']).unwrap_or(self.0.len());
        let token = &self.0[..end];
        self.0 = &self.0[end..];
        if matches!(token, "all" | "tip" | "merge" | "tagged") {
            return Ok(Predicate::Flag(token));
        }
        let at = token.find(['=', '<', '>']).ok_or("filter")?;
        let key = &token[..at];
        let value = &token[at + 1..];
        let op = token.as_bytes()[at];
        match key {
            "id" | "added" | "removed" | "files" => Ok(Predicate::Compare(
                key,
                op,
                numeric(value).map_err(|_| "filter")?,
            )),
            "path" if op == b'=' && path(value).is_ok() => Ok(Predicate::Text(key, value)),
            "message" | "contains" if op == b'=' && valid_word(value) => {
                Ok(Predicate::Text(key, value))
            }
            _ => Err("filter"),
        }
    }
}
pub fn query(db: &Repo, id: usize, filter: &str) -> Answer<String> {
    let mut parser = Parser(filter);
    let predicate = parser.parse()?;
    if !parser.0.is_empty() {
        return Err("filter");
    }
    Ok(csv(db.ancestors([id]).into_iter().rev().filter(|&i| {
        i != 0 && predicate.accepts(db, i, &mut None)
    })))
}

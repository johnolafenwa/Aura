use crate::{changes, Tree};
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet};

pub type Answer<T> = Result<T, &'static str>;
pub type Refs = BTreeMap<String, usize>;

pub fn csv(values: impl IntoIterator<Item = impl ToString>) -> String {
    let mut out = String::new();
    for value in values {
        if !out.is_empty() {
            out.push(',')
        }
        out.push_str(&value.to_string());
    }
    if out.is_empty() {
        out.push('-')
    }
    out
}
pub fn valid_word(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}
pub fn path(s: &str) -> Answer<&str> {
    if s.split('/')
        .all(|part| valid_word(part) && !matches!(part, "." | ".."))
    {
        Ok(s)
    } else {
        Err("path")
    }
}
pub fn text(s: &str) -> Answer<()> {
    if s.split('|').count() > 256 || !s.split('|').all(valid_word) {
        Err("text")
    } else {
        Ok(())
    }
}
pub fn name(s: &str) -> Answer<&str> {
    if s != "HEAD"
        && s.starts_with(|c: char| c.is_ascii_alphabetic())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    {
        Ok(s)
    } else {
        Err("name")
    }
}
pub fn numeric(s: &str) -> Answer<usize> {
    if !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err("range");
    }
    s.parse().map_err(|_| "range")
}
pub fn hash(n: i64, data: &[u8]) -> i64 {
    data.iter()
        .fold(n, |d, &byte| (31 * d + byte as i64) % 1_000_000_007)
}
pub fn paths<'a>(trees: impl IntoIterator<Item = &'a Tree>) -> BTreeSet<&'a str> {
    trees
        .into_iter()
        .flat_map(|tree| tree.keys().map(String::as_str))
        .collect()
}
pub fn count_changes(a: &Tree, b: &Tree) -> usize {
    paths([a, b])
        .into_iter()
        .filter(|&p| a.get(p) != b.get(p))
        .count()
}
pub fn replace(tree: &mut Tree, p: &str, blob: Option<usize>) {
    if let Some(id) = blob {
        tree.insert(p.to_string(), id);
    } else {
        tree.remove(p);
    }
}
pub fn transfer(from: &Tree, to: &mut Tree, key: &str) -> Answer<()> {
    if key == "*" {
        *to = from.clone();
        return Ok(());
    }
    path(key)?;
    if !from.contains_key(key) && !to.contains_key(key) {
        return Err("missing");
    }
    replace(to, key, from.get(key).copied());
    Ok(())
}
#[derive(Clone, PartialEq, Eq)]
pub struct Commit {
    pub first: usize,
    pub second: Option<usize>,
    pub message: String,
    pub tree: Tree,
}
impl Commit {
    pub fn parents(&self) -> impl Iterator<Item = usize> {
        std::iter::once(self.first).chain(self.second)
    }
}
#[derive(Clone)]
pub struct Shelf {
    pub base: usize,
    pub index: Tree,
    pub work: Tree,
}
#[derive(Clone)]
pub struct Repo {
    pub blobs: Vec<String>,
    pub interned: HashMap<String, usize>,
    pub commits: Vec<Commit>,
    pub branches: Refs,
    pub tags: Refs,
    pub current: String,
    pub index: Tree,
    pub work: Tree,
    pub pending: Option<usize>,
    pub conflicts: BTreeSet<String>,
    pub shelves: BTreeMap<String, Shelf>,
}

impl Repo {
    pub fn new() -> Self {
        let root = Commit {
            first: 0,
            second: None,
            message: "root".into(),
            tree: Tree::default(),
        };
        Self {
            blobs: vec![String::new()],
            interned: HashMap::new(),
            commits: vec![root],
            branches: BTreeMap::from([("main".into(), 0)]),
            tags: Refs::new(),
            current: "main".into(),
            index: Tree::default(),
            work: Tree::default(),
            pending: None,
            conflicts: BTreeSet::new(),
            shelves: BTreeMap::new(),
        }
    }
    pub fn intern(&mut self, contents: &str) -> usize {
        if let Some(&id) = self.interned.get(contents) {
            return id;
        }
        let id = self.blobs.len();
        self.blobs.push(contents.to_string());
        self.interned.insert(contents.to_string(), id);
        id
    }
    pub fn write_file(&mut self, key: &str, value: &str) -> Answer<()> {
        path(key)?;
        text(value)?;
        let blob = self.intern(value);
        self.work.insert(key.into(), blob);
        Ok(())
    }
    pub fn reference(&mut self, key: &str, target: usize, tag: bool) -> Answer<()> {
        self.available(key)?;
        let targets = if tag {
            &mut self.tags
        } else {
            &mut self.branches
        };
        targets.insert(key.to_string(), target);
        Ok(())
    }
    pub fn switch(&mut self, key: &str) -> Answer<()> {
        self.clean()?;
        let id = *self.branches.get(name(key)?).ok_or("missing")?;
        self.current = key.into();
        self.checkout(id);
        Ok(())
    }
    pub fn drop_reference(&mut self, key: &str) -> Answer<()> {
        name(key)?;
        if self.current == key {
            return Err("current");
        }
        self.branches
            .remove(key)
            .or_else(|| self.tags.remove(key))
            .ok_or("missing")?;
        Ok(())
    }
    pub fn head(&self) -> usize {
        self.branches[&self.current]
    }
    pub fn tip(&self) -> &Tree {
        &self.commits[self.head()].tree
    }
    pub fn set_head(&mut self, id: usize) {
        *self.branches.get_mut(&self.current).unwrap() = id
    }
    pub fn clean(&self) -> Answer<()> {
        if self.pending.is_some() {
            return Err("pending");
        }
        if self.tip() != &self.index || self.index != self.work {
            return Err("dirty");
        }
        Ok(())
    }
    pub fn checkout(&mut self, id: usize) {
        self.set_head(id);
        self.work = self.commits[id].tree.clone();
        self.index = self.work.clone();
        self.conflicts.clear();
        self.pending = None;
    }
    pub fn available(&self, key: &str) -> Answer<()> {
        name(key)?;
        if self.branches.contains_key(key) || self.tags.contains_key(key) {
            Err("exists")
        } else {
            Ok(())
        }
    }
    pub fn resolve(&self, revision: &str) -> Answer<usize> {
        let (key, back) = revision.split_once('~').map_or((revision, "0"), |p| p);
        let mut id = if key == "HEAD" {
            self.head()
        } else if let Some(&i) = self.branches.get(key).or_else(|| self.tags.get(key)) {
            i
        } else {
            numeric(key).map_err(|_| "revision")?
        };
        if id >= self.commits.len() {
            return Err("revision");
        }
        for _ in 0..numeric(back).map_err(|_| "revision")? {
            if id == 0 {
                return Err("revision");
            }
            id = self.commits[id].first;
        }
        Ok(id)
    }
    pub fn tree(&self, key: &str) -> Answer<&Tree> {
        match key {
            ":work" => Ok(&self.work),
            ":index" => Ok(&self.index),
            _ => Ok(&self.commits[self.resolve(key)?].tree),
        }
    }
    pub fn digest(&self, tree: &Tree) -> i64 {
        let mut d = 0;
        for (p, id) in tree {
            d = hash(d, p.as_bytes());
            d = hash(d, b"=");
            d = hash(d, self.blobs[*id].as_bytes());
            d = hash(d, b"\n");
        }
        d
    }
    pub fn ancestors(&self, seeds: impl IntoIterator<Item = usize>) -> BTreeSet<usize> {
        let mut seen = BTreeSet::new();
        let mut todo: Vec<_> = seeds.into_iter().collect();
        while let Some(id) = todo.pop() {
            if seen.insert(id) && id != 0 {
                todo.extend(self.commits[id].parents())
            }
        }
        seen
    }
    pub fn base(&self, a: usize, b: usize) -> usize {
        // Descending IDs are a reverse topological order. The first node
        // visited from both sides is the greatest common ancestor.
        let mut todo = BinaryHeap::from([(a, 0usize), (b, 1usize)]);
        let mut seen = [HashSet::new(), HashSet::new()];
        while let Some((id, side)) = todo.pop() {
            if seen[1 - side].contains(&id) {
                return id;
            }
            if id > 0 && seen[side].insert(id) {
                todo.extend(self.commits[id].parents().map(|p| (p, side)))
            }
        }
        0
    }
    pub fn reachable(&self) -> String {
        let roots = self
            .branches
            .values()
            .chain(self.tags.values())
            .copied()
            .chain(self.pending)
            .chain(self.shelves.values().map(|s| s.base));
        let commits = self.ancestors(roots);
        let mut blobs = HashSet::new();
        for tree in commits
            .iter()
            .map(|&id| &self.commits[id].tree)
            .chain([&self.index, &self.work])
            .chain(self.shelves.values().flat_map(|s| [&s.index, &s.work]))
        {
            blobs.extend(tree.values().copied())
        }
        format!("commits={} blobs={}", commits.len() - 1, blobs.len())
    }
    pub fn save_commit(&mut self, first: usize, second: Option<usize>, message: &str) -> usize {
        let id = self.commits.len();
        self.commits.push(Commit {
            first,
            second,
            message: message.into(),
            tree: self.index.clone(),
        });
        self.set_head(id);
        self.pending = None;
        self.conflicts.clear();
        id
    }
    pub fn commit(&mut self, message: &str, amend: bool) -> Answer<usize> {
        if !valid_word(message) {
            return Err("text");
        }
        let head = self.head();
        if amend {
            if self.pending.is_some() {
                return Err("pending");
            }
            if head == 0 {
                return Err("root");
            }
            let old = &self.commits[head];
            return Ok(self.save_commit(old.first, old.second, message));
        }
        if !self.conflicts.is_empty() {
            return Err("unresolved");
        }
        if self.index == *self.tip() && self.pending.is_none() {
            return Err("empty");
        }
        Ok(self.save_commit(head, self.pending, message))
    }

    fn combine(&mut self, base: &Tree, ours: &Tree, theirs: &Tree) -> (Tree, BTreeSet<String>) {
        let mut tree = ours.clone();
        let mut conflicts = BTreeSet::new();
        for key in paths([base, ours, theirs]) {
            let (a, b, c) = (
                base.get(key).copied(),
                ours.get(key).copied(),
                theirs.get(key).copied(),
            );
            if b == c || a == c {
                continue;
            }
            if a == b {
                replace(&mut tree, key, c);
                continue;
            }
            if let (Some(start), Some(left), Some(right)) = (a, b, c) {
                if let Some(merged) =
                    changes::merge(&self.blobs[start], &self.blobs[left], &self.blobs[right])
                {
                    tree.insert(key.to_string(), self.intern(&merged));
                    continue;
                }
            }
            conflicts.insert(key.to_string());
        }
        (tree, conflicts)
    }
    fn rollback_blobs(&mut self, length: usize) {
        while self.blobs.len() > length {
            let value = self.blobs.pop().unwrap();
            self.interned.remove(&value);
        }
    }
    pub fn apply(&mut self, id: usize, reverse: bool, message: &str) -> Answer<usize> {
        self.clean()?;
        if id == 0 {
            return Err("root");
        }
        if !valid_word(message) {
            return Err("text");
        }
        let parent = self.commits[id].first;
        let (base, source) = if reverse { (id, parent) } else { (parent, id) };
        let before = self.blobs.len();
        let base = self.commits[base].tree.clone();
        let incoming = self.commits[source].tree.clone();
        let own = self.index.clone();
        let (tree, conflicts) = self.combine(&base, &own, &incoming);
        if !conflicts.is_empty() {
            self.rollback_blobs(before);
            return Err("conflict");
        }
        if tree == self.index {
            return Err("empty");
        }
        self.index = tree;
        self.work = self.index.clone();
        self.commit(message, false)
    }
    pub fn merge(&mut self, target: usize, message: &str, rebase: bool) -> Answer<String> {
        self.clean()?;
        if !valid_word(message) {
            return Err("text");
        }
        let head = self.head();
        let common = self.base(head, target);
        if common == target {
            return Ok(format!("unchanged {head}"));
        }
        if common == head {
            self.checkout(target);
            return Ok(format!("fast {target}"));
        }
        if rebase {
            return self.rebase(common, target);
        }
        let (tree, conflicts) = self.combine(
            &self.commits[common].tree.clone(),
            &self.index.clone(),
            &self.commits[target].tree.clone(),
        );
        self.work = tree.clone();
        self.index = tree;
        self.pending = Some(target);
        self.conflicts = conflicts;
        if self.conflicts.is_empty() {
            Ok(format!("merge {}", self.commit(message, false)?))
        } else {
            Ok(format!("conflict {}", csv(&self.conflicts)))
        }
    }
    fn rebase(&mut self, common: usize, target: usize) -> Answer<String> {
        let mut id = self.head();
        let mut replay = vec![];
        while id != common {
            if id == 0 || self.commits[id].second.is_some() {
                return Err("nonlinear");
            }
            replay.push(id);
            id = self.commits[id].first;
        }
        let old = self.head();
        let (blobs, commits) = (self.blobs.len(), self.commits.len());
        self.checkout(target);
        let (mut applied, mut skipped) = (0, 0);
        for i in replay.into_iter().rev() {
            match self.apply(i, false, &self.commits[i].message.clone()) {
                Ok(_) => applied += 1,
                Err("empty") => skipped += 1,
                Err(e) => {
                    self.checkout(old);
                    self.commits.truncate(commits);
                    self.rollback_blobs(blobs);
                    return Err(e);
                }
            }
        }
        Ok(format!(
            "rebased {} applied={applied} skipped={skipped}",
            self.head()
        ))
    }
    pub fn squash(&mut self, n: usize, message: &str) -> Answer<usize> {
        self.clean()?;
        if n < 2 {
            return Err("range");
        }
        if !valid_word(message) {
            return Err("text");
        }
        let mut id = self.head();
        for _ in 0..n {
            if id == 0 {
                return Err("range");
            }
            if self.commits[id].second.is_some() {
                return Err("nonlinear");
            }
            id = self.commits[id].first;
        }
        Ok(self.save_commit(id, None, message))
    }
    pub fn shelve(&mut self, key: &str) -> Answer<()> {
        name(key)?;
        if self.pending.is_some() {
            return Err("pending");
        }
        if self.shelves.contains_key(key) {
            return Err("exists");
        }
        if self.clean().is_ok() {
            return Err("empty");
        }
        self.shelves.insert(
            key.into(),
            Shelf {
                base: self.head(),
                index: self.index.clone(),
                work: self.work.clone(),
            },
        );
        self.checkout(self.head());
        Ok(())
    }
    pub fn unshelve(&mut self, key: &str) -> Answer<()> {
        self.clean()?;
        let saved = self.shelves.get(name(key)?).ok_or("missing")?.clone();
        if saved.base == self.head() {
            self.index = saved.index;
            self.work = saved.work;
            return Ok(());
        }
        let before = self.blobs.len();
        let origin = self.commits[saved.base].tree.clone();
        let head = self.index.clone();
        let (index, a) = self.combine(&origin, &head, &saved.index);
        let (work, b) = self.combine(&origin, &head, &saved.work);
        if !a.is_empty() || !b.is_empty() {
            self.rollback_blobs(before);
            return Err("conflict");
        }
        self.index = index;
        self.work = work;
        Ok(())
    }
    pub fn triple(&self, p: &str) -> Answer<[Option<usize>; 3]> {
        if !self.conflicts.contains(path(p)?) {
            return Err("missing");
        }
        let incoming = self.pending.ok_or("pending")?;
        let base = self.base(self.head(), incoming);
        Ok([base, self.head(), incoming].map(|i| self.commits[i].tree.get(p).copied()))
    }
    pub fn resolve_path(&mut self, p: &str, side: &str) -> Answer<()> {
        let [base, ours, theirs] = self.triple(p)?;
        let blob = match side {
            "ours" => ours,
            "theirs" => theirs,
            "base" => base,
            "work" => self.work.get(p).copied(),
            _ => return Err("command"),
        };
        replace(&mut self.index, p, blob);
        replace(&mut self.work, p, blob);
        self.conflicts.remove(p);
        Ok(())
    }
    pub fn markers(&mut self, p: &str) -> Answer<()> {
        let [base, ours, theirs] = self.triple(p)?;
        let mut lines = vec![];
        for (label, blob) in [("OURS", ours), ("BASE", base), ("THEIRS", theirs)] {
            lines.push(label);
            if let Some(id) = blob {
                lines.extend(self.blobs[id].split('|'))
            }
        }
        lines.push("END");
        if lines.len() > 256 {
            return Err("range");
        }
        let content = lines.join("|");
        let id = self.intern(&content);
        replace(&mut self.work, p, Some(id));
        Ok(())
    }
}

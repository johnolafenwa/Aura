// Share sorted snapshots between HEAD, index, work and history. When a
// file changes copy only the list of handles. Paths are shared too.
mod changes;
mod driver;
mod history;
mod pack;
mod patterns;
mod store;
use pack as codec;
use std::{fmt::Write, rc::Rc};
use store::*;

type Entry = (Rc<String>, usize);

#[derive(Clone, Default, Eq)]
pub struct Tree(Rc<Vec<Entry>>);
impl PartialEq for Tree {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0) || self.0 == other.0
    }
}
fn expose(entry: &Entry) -> (&String, &usize) {
    (&entry.0, &entry.1)
}
impl<'a> IntoIterator for &'a Tree {
    type Item = (&'a String, &'a usize);
    type IntoIter = std::iter::Map<std::slice::Iter<'a, Entry>, fn(&'a Entry) -> Self::Item>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter().map(expose)
    }
}
impl Tree {
    fn iter(&self) -> impl Iterator<Item = (&String, &usize)> {
        self.into_iter()
    }
    fn keys(&self) -> impl Iterator<Item = &String> {
        self.0.iter().map(|(p, _)| p.as_ref())
    }
    fn values(&self) -> impl Iterator<Item = &usize> {
        self.0.iter().map(|(_, v)| v)
    }
    fn values_mut(&mut self) -> impl Iterator<Item = &mut usize> {
        Rc::make_mut(&mut self.0).iter_mut().map(|(_, v)| v)
    }
    fn len(&self) -> usize {
        self.0.len()
    }
    fn last_key_value(&self) -> Option<(&String, &usize)> {
        self.0.last().map(expose)
    }
    fn find(&self, key: &str) -> Result<usize, usize> {
        self.0.binary_search_by(|(p, _)| p.as_str().cmp(key))
    }
    fn get(&self, key: &str) -> Option<&usize> {
        self.find(key).ok().map(|i| &self.0[i].1)
    }
    fn contains_key(&self, key: &str) -> bool {
        self.find(key).is_ok()
    }
    fn insert(&mut self, key: String, id: usize) {
        match self.find(&key) {
            Ok(index) if self.0[index].1 == id => {}
            Ok(index) => Rc::make_mut(&mut self.0)[index].1 = id,
            Err(index) => Rc::make_mut(&mut self.0).insert(index, (Rc::new(key), id)),
        }
    }
    fn remove(&mut self, key: &str) -> Option<usize> {
        let index = self.find(key).ok()?;
        Some(Rc::make_mut(&mut self.0).remove(index).1)
    }
}

// The private pack keeps all blobs, including unreachable ones, but
// records only differences against the first parent of each commit.
// The portable bundle remains byte-for-byte independent of this format.
fn delta<'a>(before: &'a Tree, after: &'a Tree, changes: &mut Vec<(&'a str, usize)>) {
    changes.clear();
    let (mut i, mut j) = (0, 0);
    while i < before.len() || j < after.len() {
        match (before.0.get(i), after.0.get(j)) {
            (Some((a, old)), Some((b, new))) if a == b => {
                if old != new {
                    changes.push((a.as_str(), *new))
                }
                i += 1;
                j += 1;
            }
            (Some((a, _)), Some((b, _))) if a < b => {
                changes.push((a.as_str(), 0));
                i += 1;
            }
            (_, Some((b, new))) => {
                changes.push((b.as_str(), *new));
                j += 1
            }
            (Some((a, _)), None) => {
                changes.push((a.as_str(), 0));
                i += 1
            }
            _ => break,
        }
    }
}

fn write_history(db: &Repo, output: &mut String) {
    writeln!(output, "contents {}", db.blobs.len() - 1).unwrap();
    for value in db.blobs.iter().skip(1) {
        writeln!(output, "b {value}").unwrap()
    }
    writeln!(output, "revisions {}", db.commits.len() - 1).unwrap();
    let mut changed = Vec::new();
    for c in db.commits.iter().skip(1) {
        delta(&db.commits[c.first].tree, &c.tree, &mut changed);
        writeln!(
            output,
            "c {} {} {} {}",
            c.first,
            c.second.unwrap_or(0),
            c.message,
            changed.len()
        )
        .unwrap();
        for (key, id) in &changed {
            writeln!(output, "p {key} {id}").unwrap()
        }
    }
}

fn read_history(reader: &mut pack::Reader) -> Answer<Repo> {
    let mut db = Repo::new();
    let count = reader.count("contents")?;
    for id in 1..=count {
        let [value] = reader.row("b")?;
        if db.intern(value) != id {
            return Err("corrupt");
        }
    }
    let revisions = reader.count("revisions")?;
    for i in 1..=revisions {
        let [a, b, message, amount] = reader.row("c")?;
        let (first, merge, n) = (numeric(a)?, numeric(b)?, numeric(amount)?);
        if first >= i || merge >= i {
            return Err("corrupt");
        }
        let second = (merge != 0).then_some(merge);
        let mut tree = db.commits[first].tree.clone();
        let mut previous = "";
        for _ in 0..n {
            let [key, id] = reader.row("p")?;
            let blob = numeric(id)?;
            if key <= previous || blob > count || tree.get(key).copied().unwrap_or(0) == blob {
                return Err("corrupt");
            }
            if blob == 0 {
                tree.remove(key);
            } else {
                tree.insert(key.into(), blob)
            }
            previous = key;
        }
        db.commits.push(Commit {
            first,
            second,
            message: message.into(),
            tree,
        });
    }
    Ok(db)
}

fn main() {
    driver::main()
}

use crate::{store::*, Tree};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    fs,
    path::Path,
};

fn valid_tree(db: &Repo, tree: &Tree) -> bool {
    tree.iter()
        .all(|(key, &blob)| path(key).is_ok() && blob > 0 && blob < db.blobs.len())
}
pub fn verify(db: &Repo) -> Answer<String> {
    if db.interned.len() + 1 != db.blobs.len() || !db.branches.contains_key(&db.current) {
        return Err("corrupt");
    }
    for (id, blob) in db.blobs.iter().enumerate().skip(1) {
        if text(blob).is_err() || db.interned.get(blob) != Some(&id) {
            return Err("corrupt");
        }
    }
    for (i, c) in db.commits.iter().enumerate().skip(1) {
        if !valid_word(&c.message) || c.first >= i || !valid_tree(db, &c.tree) {
            return Err("corrupt");
        }
        if let Some(other) = c.second {
            if other == 0 || other >= i || other == c.first {
                return Err("corrupt");
            }
            let common = db.base(c.first, other);
            if common == other || common == c.first {
                return Err("corrupt");
            }
        }
    }
    for (key, &id) in db.branches.iter().chain(&db.tags) {
        if name(key).is_err() || id >= db.commits.len() {
            return Err("corrupt");
        }
    }
    if db.tags.keys().any(|k| db.branches.contains_key(k)) {
        return Err("corrupt");
    }
    if !valid_tree(db, &db.index) || !valid_tree(db, &db.work) {
        return Err("corrupt");
    }
    for (key, s) in &db.shelves {
        if name(key).is_err()
            || s.base >= db.commits.len()
            || !valid_tree(db, &s.index)
            || !valid_tree(db, &s.work)
        {
            return Err("corrupt");
        }
    }
    if let Some(other) = db.pending {
        if other >= db.commits.len() || other == 0 || other == db.head() {
            return Err("corrupt");
        }
        if db.conflicts.iter().any(|p| path(p).is_err()) {
            return Err("corrupt");
        }
    } else if !db.conflicts.is_empty() {
        return Err("corrupt");
    }
    Ok(format!(
        "ok blobs={} commits={} branches={} tags={}",
        db.blobs.len() - 1,
        db.commits.len() - 1,
        db.branches.len(),
        db.tags.len()
    ))
}

fn write_files(out: &mut String, tree: &Tree) {
    for (key, id) in tree {
        writeln!(out, "file {key} {id}").unwrap()
    }
}
fn write_tree(out: &mut String, key: &str, tree: &Tree) {
    writeln!(out, "{key} {}", tree.len()).unwrap();
    write_files(out, tree);
}
fn optional(id: Option<usize>) -> String {
    id.map(|i| i.to_string()).unwrap_or_else(|| "-1".into())
}
pub(crate) fn objects(db: &Repo, out: &mut String) {
    writeln!(out, "blobs {}", db.blobs.len() - 1).unwrap();
    for (id, text) in db.blobs.iter().enumerate().skip(1) {
        writeln!(out, "blob {id} {text}").unwrap()
    }
    writeln!(out, "commits {}", db.commits.len() - 1).unwrap();
    for (id, c) in db.commits.iter().enumerate().skip(1) {
        writeln!(
            out,
            "commit {id} {} {} {} {}",
            c.first,
            optional(c.second),
            c.message,
            c.tree.len()
        )
        .unwrap();
        write_files(out, &c.tree);
    }
}
fn refs(out: &mut String, kind: &str, values: &Refs) {
    writeln!(out, "{kind} {}", values.len()).unwrap();
    for (key, id) in values {
        writeln!(out, "ref {key} {id}").unwrap()
    }
}
fn state(db: &Repo, out: &mut String) {
    refs(out, "branches", &db.branches);
    refs(out, "tags", &db.tags);
    writeln!(out, "head {} {}", db.current, optional(db.pending)).unwrap();
    write_tree(out, "index", &db.index);
    write_tree(out, "work", &db.work);
    writeln!(out, "conflicts {}", db.conflicts.len()).unwrap();
    for key in &db.conflicts {
        writeln!(out, "conflict {key}").unwrap()
    }
    writeln!(out, "shelves {}", db.shelves.len()).unwrap();
    for (key, s) in &db.shelves {
        writeln!(out, "shelf {key} {}", s.base).unwrap();
        write_tree(out, "index", &s.index);
        write_tree(out, "work", &s.work);
    }
}
fn seal(mut body: String) -> String {
    let sum = hash(0, body.as_bytes());
    writeln!(body, "check {sum}").unwrap();
    body
}
fn unseal(data: &str) -> Answer<&str> {
    let (body, digest) = data.rsplit_once("check ").ok_or("corrupt")?;
    if !body.ends_with('\n') || digest != format!("{}\n", hash(0, body.as_bytes())) {
        return Err("corrupt");
    }
    Ok(body)
}
fn write(dir: &Path, name: &str, bytes: &[u8]) -> Answer<()> {
    let temp = dir.join("pending.tmp");
    fs::write(&temp, bytes).map_err(|_| "io")?;
    fs::rename(&temp, dir.join(name)).map_err(|_| "io")
}
fn encode(db: &Repo) -> String {
    let mut data = String::from("STORE 1\n");
    crate::write_history(db, &mut data);
    state(db, &mut data);
    seal(data)
}
pub fn persist(db: &Repo, dir: &Path) -> Answer<()> {
    write(dir, "store.pack", encode(db).as_bytes())
}

pub(crate) struct Reader<'s> {
    lines: std::str::SplitTerminator<'s, char>,
}
impl<'s> Reader<'s> {
    fn new(body: &'s str, header: &str) -> Answer<Self> {
        let mut lines = body.split_terminator('\n');
        if lines.next() != Some(header) {
            return Err("corrupt");
        }
        Ok(Self { lines })
    }
    pub(crate) fn row<const N: usize>(&mut self, keyword: &str) -> Answer<[&'s str; N]> {
        let mut fields = self.lines.next().ok_or("corrupt")?.split(' ');
        if fields.next() != Some(keyword) {
            return Err("corrupt");
        }
        let mut result = [""; N];
        for part in &mut result {
            *part = fields.next().ok_or("corrupt")?;
            if part.is_empty() {
                return Err("corrupt");
            }
        }
        if fields.next().is_some() {
            return Err("corrupt");
        }
        Ok(result)
    }
    pub(crate) fn count(&mut self, keyword: &str) -> Answer<usize> {
        let [count] = self.row(keyword)?;
        numeric(count)
    }
    fn files(&mut self, count: usize, max: usize) -> Answer<Tree> {
        let mut tree = Tree::default();
        for _ in 0..count {
            let [p, n] = self.row("file")?;
            let id = numeric(n)?;
            if id == 0
                || id > max
                || tree
                    .last_key_value()
                    .is_some_and(|(key, _)| key.as_str() >= p)
            {
                return Err("corrupt");
            }
            tree.insert(path(p)?.to_owned(), id);
        }
        Ok(tree)
    }
    fn tree(&mut self, kind: &str, max: usize) -> Answer<Tree> {
        let count = self.count(kind)?;
        self.files(count, max)
    }
    pub(crate) fn objects(&mut self, bundle: bool) -> Answer<Repo> {
        let mut db = Repo::new();
        let n = self.count("blobs")?;
        for id in 1..=n {
            let [actual, value] = self.row("blob")?;
            if id != numeric(actual)? || text(value).is_err() {
                return Err("corrupt");
            }
            if bundle && value <= db.blobs[id - 1].as_str() {
                return Err("corrupt");
            }
            if db.intern(value) != id {
                return Err("corrupt");
            }
        }
        let count = self.count("commits")?;
        for id in 1..=count {
            let [actual, parent, merge, message, size] = self.row("commit")?;
            if id != numeric(actual)? || !valid_word(message) {
                return Err("corrupt");
            }
            let first = numeric(parent)?;
            let second = parse_optional(merge)?;
            if first >= id || second.is_some_and(|p| p == 0 || p >= id || p == first) {
                return Err("corrupt");
            }
            let tree = self.files(numeric(size)?, n)?;
            db.commits.push(Commit {
                first,
                second,
                message: message.into(),
                tree,
            });
        }
        Ok(db)
    }
    fn refs(&mut self, kind: &str) -> Answer<Refs> {
        let mut result = Refs::new();
        let n = self.count(kind)?;
        for _ in 0..n {
            let [key, id] = self.row("ref")?;
            if result.insert(name(key)?.into(), numeric(id)?).is_some() {
                return Err("corrupt");
            }
        }
        Ok(result)
    }
    fn state(&mut self, db: &mut Repo) -> Answer<()> {
        let max = db.blobs.len() - 1;
        db.branches = self.refs("branches")?;
        db.tags = self.refs("tags")?;
        let [head, merge] = self.row("head")?;
        db.current = name(head)?.into();
        db.pending = parse_optional(merge)?;
        db.index = self.tree("index", max)?;
        db.work = self.tree("work", max)?;
        for _ in 0..self.count("conflicts")? {
            let [p] = self.row("conflict")?;
            if !db.conflicts.insert(path(p)?.into()) {
                return Err("corrupt");
            }
        }
        for _ in 0..self.count("shelves")? {
            let [key, base] = self.row("shelf")?;
            let shelf = Shelf {
                base: numeric(base)?,
                index: self.tree("index", max)?,
                work: self.tree("work", max)?,
            };
            if db.shelves.insert(name(key)?.into(), shelf).is_some() {
                return Err("corrupt");
            }
        }
        Ok(())
    }
    fn finish(mut self) -> Answer<()> {
        if self.lines.next().is_none() {
            Ok(())
        } else {
            Err("corrupt")
        }
    }
}
fn parse_optional(value: &str) -> Answer<Option<usize>> {
    if value == "-1" {
        Ok(None)
    } else {
        Ok(Some(numeric(value)?))
    }
}
fn decode(data: &str) -> Answer<Repo> {
    let mut reader = Reader::new(unseal(data)?, "STORE 1")?;
    let mut db = crate::read_history(&mut reader)?;
    reader.state(&mut db)?;
    reader.finish()?;
    verify(&db)?;
    Ok(db)
}
pub fn load(dir: &Path) -> Answer<Repo> {
    match fs::read_to_string(dir.join("store.pack")) {
        Ok(data) => decode(&data).map_err(|_| "corrupt"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Repo::new()),
        Err(_) => Err("corrupt"),
    }
}

struct Bundle {
    db: Repo,
    tip: usize,
}
impl Bundle {
    fn snapshot(db: &Repo, tip: usize) -> Self {
        let live = db.ancestors([tip]);
        let mut contents = BTreeSet::new();
        for &i in &live {
            for &blob in db.commits[i].tree.values() {
                contents.insert(&db.blobs[blob]);
            }
        }
        let mut out = Repo::new();
        for value in contents {
            out.intern(value);
        }
        let mut ids = BTreeMap::from([(0, 0)]);
        for i in live.into_iter().filter(|&i| i != 0) {
            let original = &db.commits[i];
            let mut tree = Tree::default();
            for (p, &v) in &original.tree {
                tree.insert(p.clone(), out.interned[&db.blobs[v]]);
            }
            let id = out.commits.len();
            out.commits.push(Commit {
                first: ids[&original.first],
                second: original.second.map(|p| ids[&p]),
                message: original.message.clone(),
                tree,
            });
            ids.insert(i, id);
        }
        Self {
            db: out,
            tip: ids[&tip],
        }
    }
    fn encode(&self) -> String {
        let mut out = String::from("REVISION 1\n");
        objects(&self.db, &mut out);
        writeln!(out, "tip {}", self.tip).unwrap();
        seal(out)
    }
    fn decode(data: &str) -> Answer<Self> {
        let mut reader = Reader::new(unseal(data)?, "REVISION 1")?;
        let db = reader.objects(true)?;
        let tip = reader.count("tip")?;
        reader.finish()?;
        verify(&db)?;
        if tip >= db.commits.len() || db.ancestors([tip]).len() != db.commits.len() {
            return Err("corrupt");
        }
        let used: BTreeSet<_> = db.commits.iter().flat_map(|c| c.tree.values()).collect();
        if used.len() + 1 != db.blobs.len() {
            return Err("corrupt");
        }
        let bundle = Self { db, tip };
        if bundle.encode() != data {
            return Err("corrupt");
        }
        Ok(bundle)
    }
    fn summary(&self) -> String {
        let files = self.db.commits.iter().map(|c| c.tree.len()).sum::<usize>();
        format!(
            "bundle commits={} blobs={} files={files}",
            self.db.commits.len() - 1,
            self.db.blobs.len() - 1
        )
    }
    fn import(self, db: &mut Repo, branch: &str) -> String {
        let old_commits = db.commits.len();
        let old_blobs = db.blobs.len();
        let mut mapping = vec![0];
        for contents in self.db.blobs.iter().skip(1) {
            mapping.push(db.intern(contents))
        }
        let mut ids = vec![0];
        for mut incoming in self.db.commits.into_iter().skip(1) {
            incoming.first = ids[incoming.first];
            incoming.second = incoming.second.map(|p| ids[p]);
            for blob in incoming.tree.values_mut() {
                *blob = mapping[*blob]
            }
            let matching = db
                .commits
                .iter()
                .enumerate()
                .skip(1)
                .find(|(_, c)| **c == incoming);
            if let Some((id, _)) = matching {
                ids.push(id)
            } else {
                ids.push(db.commits.len());
                db.commits.push(incoming)
            }
        }
        let local = ids[self.tip];
        db.branches.insert(branch.into(), local);
        format!(
            "import {local} commits={} blobs={}",
            db.commits.len() - old_commits,
            db.blobs.len() - old_blobs
        )
    }
}
pub fn export(db: &Repo, dir: &Path, tip: usize, key: &str) -> Answer<String> {
    name(key)?;
    let bundle = Bundle::snapshot(db, tip);
    write(dir, &format!("{key}.bundle"), bundle.encode().as_bytes())?;
    Ok(bundle.summary())
}
pub fn receive(db: &mut Repo, dir: &Path, key: &str, branch: Option<&str>) -> Answer<String> {
    name(key)?;
    if let Some(target) = branch {
        db.available(target)?
    }
    let file = fs::read_to_string(dir.join(format!("{key}.bundle"))).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "missing"
        } else {
            "corrupt"
        }
    })?;
    let bundle = Bundle::decode(&file).map_err(|_| "corrupt")?;
    if let Some(key) = branch {
        Ok(bundle.import(db, key))
    } else {
        Ok(bundle.summary())
    }
}

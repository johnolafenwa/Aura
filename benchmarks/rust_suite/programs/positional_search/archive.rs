use crate::evaluate;
use crate::query::Query;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    fs,
    path::Path,
};

pub type Answer<T> = Result<T, &'static str>;
pub type Positions = [Vec<usize>; 2];
pub type Postings = BTreeMap<usize, Positions>;
pub type Index = BTreeMap<String, Postings>;
pub type Bag = BTreeMap<String, i64>;

pub fn number(text: &str, max: usize) -> Answer<usize> {
    if text.is_empty()
        || !text.bytes().all(|c| c.is_ascii_digit())
        || (text.len() > 1 && text.starts_with('0'))
    {
        return Err("syntax");
    }
    let n: usize = text.parse().map_err(|_| "syntax")?;
    if n > max {
        Err("syntax")
    } else {
        Ok(n)
    }
}
pub fn year(text: &str) -> Answer<usize> {
    let n = number(text, 9999)?;
    if n < 1000 {
        Err("syntax")
    } else {
        Ok(n)
    }
}
pub fn word(text: &str) -> Answer<String> {
    if !(1..=32).contains(&text.len()) || !text.bytes().all(|c| c.is_ascii_alphanumeric()) {
        return Err("syntax");
    }
    Ok(text.to_ascii_lowercase())
}
pub fn join(values: impl IntoIterator<Item = impl ToString>, sep: &str) -> String {
    let mut out = String::new();
    for v in values {
        if !out.is_empty() {
            out.push_str(sep)
        }
        out.push_str(&v.to_string());
    }
    if out.is_empty() {
        out.push('-')
    }
    out
}
pub fn rows(values: impl IntoIterator<Item = String>) -> String {
    join(values, ";")
}
pub fn csv(values: impl IntoIterator<Item = impl ToString>) -> String {
    join(values, ",")
}
pub fn checksum(start: i64, bytes: &[u8]) -> i64 {
    bytes
        .iter()
        .fold(start, |n, &b| (n * 131 + b as i64) % 1_000_000_007)
}

#[derive(Clone, PartialEq, Eq)]
pub struct Token {
    pub value: String,
    pub start: usize,
    pub end: usize,
}
#[derive(Clone, PartialEq, Eq)]
pub struct Field {
    pub raw: String,
    pub tokens: Vec<Token>,
}
impl Field {
    fn parse(raw: &str) -> Answer<Self> {
        if raw.starts_with(' ')
            || raw.ends_with(' ')
            || raw.contains("  ")
            || !raw.bytes().all(|c| (32..=126).contains(&c) && c != b'|')
        {
            return Err("syntax");
        }
        let mut tokens = vec![];
        let bytes = raw.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if !bytes[i].is_ascii_alphanumeric() {
                i += 1;
                continue;
            }
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_alphanumeric() {
                i += 1
            }
            tokens.push(Token {
                value: word(&raw[start..i])?,
                start,
                end: i,
            });
        }
        if !(1..=256).contains(&tokens.len()) {
            return Err("syntax");
        }
        Ok(Field {
            raw: raw.into(),
            tokens,
        })
    }
    pub fn normalized(&self) -> Vec<&str> {
        self.tokens.iter().map(|w| w.value.as_str()).collect()
    }
}
#[derive(Clone, PartialEq, Eq)]
pub struct Revision {
    pub live: bool,
    pub year: usize,
    pub category: String,
    pub fields: [Field; 2],
}
impl Revision {
    pub fn parse(year_text: &str, category: &str, text: &str) -> Answer<Self> {
        let (title, body) = text.split_once('|').ok_or("syntax")?;
        Ok(Self {
            live: true,
            year: year(year_text)?,
            category: word(category)?,
            fields: [Field::parse(title)?, Field::parse(body)?],
        })
    }
    pub fn bag(&self) -> Bag {
        let mut result = Bag::new();
        if self.live {
            for field in &self.fields {
                for t in &field.tokens {
                    *result.entry(t.value.clone()).or_default() += 1;
                }
            }
        }
        result
    }
    pub fn display(&self, id: usize, revision: usize) -> String {
        format!(
            "{id}:{revision}:{}:{}:{} {}|{}",
            self.live as u8, self.year, self.category, self.fields[0].raw, self.fields[1].raw
        )
    }
    fn insert(&self, id: usize, index: &mut Index) {
        for (field, data) in self.fields.iter().enumerate() {
            for (pos, t) in data.tokens.iter().enumerate() {
                index
                    .entry(t.value.clone())
                    .or_default()
                    .entry(id)
                    .or_default()[field]
                    .push(pos)
            }
        }
    }
    fn count(&self) -> usize {
        self.fields[0].tokens.len() + self.fields[1].tokens.len()
    }
}

#[derive(Default)]
pub struct Archive {
    pub(crate) cache: crate::Cache,
    pub generation: usize,
    pub history: Vec<Vec<Revision>>,
    pub index: Index,
    pub saved: BTreeMap<String, String>,
    pub count: usize,
    tokens: usize,
    revisions: usize,
}

impl Archive {
    pub fn live(&self) -> impl Iterator<Item = (usize, &Revision)> {
        self.history.iter().enumerate().filter_map(|(index, revs)| {
            let doc = revs.last()?;
            doc.live.then_some((index + 1, doc))
        })
    }
    pub fn versions(&self, id: usize) -> Answer<&[Revision]> {
        self.history
            .get(id.wrapping_sub(1))
            .map(Vec::as_slice)
            .ok_or("missing")
    }
    pub fn version(&self, id: usize, rev: usize) -> Answer<&Revision> {
        self.versions(id)?.get(rev.wrapping_sub(1)).ok_or("missing")
    }
    pub fn get(&self, id: usize) -> Answer<&Revision> {
        let doc = self.versions(id)?.last().ok_or("missing")?;
        if doc.live {
            Ok(doc)
        } else {
            Err("removed")
        }
    }
    pub fn current(&self, id: usize, expected: usize) -> Answer<()> {
        if self.versions(id)?.len() != expected {
            return Err("stale");
        }
        Ok(())
    }
    pub fn append(&mut self, id: usize, revision: Revision) -> String {
        crate::invalidate(&mut self.cache);
        if id == self.history.len() + 1 {
            self.history.push(vec![])
        }
        let chain = &mut self.history[id - 1];
        if let Some(old) = chain.last().filter(|d| d.live) {
            for term in old.bag().keys() {
                let postings = self.index.get_mut(term).unwrap();
                postings.remove(&id);
                if postings.is_empty() {
                    self.index.remove(term);
                }
            }
            self.tokens -= old.count();
            self.count -= 1;
        }
        if revision.live {
            revision.insert(id, &mut self.index);
            self.tokens += revision.count();
            self.count += 1;
        }
        chain.push(revision);
        self.revisions += 1;
        format!("ok {id}:{}", chain.len())
    }
    pub fn stats(&self) -> String {
        format!(
            "generation={} ids={} live={} versions={} words={} tokens={}",
            self.generation,
            self.history.len(),
            self.count,
            self.revisions,
            self.index.len(),
            self.tokens
        )
    }
    pub fn check(&self) -> Answer<()> {
        let mut expected = Index::new();
        let (mut tokens, mut count, mut versions) = (0, 0, 0);
        for (offset, chain) in self.history.iter().enumerate() {
            if !chain.first().is_some_and(|v| v.live) {
                return Err("invariant");
            }
            let mut tombstones: Vec<&Revision> = vec![];
            for (i, d) in chain.iter().enumerate() {
                if !d.live {
                    let valid = i > 0
                        && chain[i - 1].live
                        && d.fields == chain[i - 1].fields
                        && d.year == chain[i - 1].year
                        && d.category == chain[i - 1].category;
                    if !valid && !tombstones.contains(&d) {
                        return Err("invariant");
                    }
                    tombstones.push(d);
                } else if i > 0 && !chain[i - 1].live && !chain[..i].contains(d) {
                    return Err("invariant");
                }
                for field in &d.fields {
                    if Field::parse(&field.raw)? != *field {
                        return Err("invariant");
                    }
                }
            }
            versions += chain.len();
            let doc = chain.last().unwrap();
            if !doc.live {
                continue;
            }
            count += 1;
            tokens += doc.count();
            doc.insert(offset + 1, &mut expected);
        }
        if expected != self.index
            || tokens != self.tokens
            || count != self.count
            || versions != self.revisions
        {
            return Err("invariant");
        }
        for (term, postings) in &self.index {
            if postings.is_empty() {
                return Err("invariant");
            }
            for (&id, positions) in postings {
                let doc = self.get(id)?;
                for (field, list) in positions.iter().enumerate() {
                    for &p in list {
                        if doc.fields[field].tokens.get(p).map(|t| &t.value) != Some(term) {
                            return Err("invariant");
                        }
                    }
                }
            }
        }
        for (key, text) in &self.saved {
            if word(key)? != *key {
                return Err("invariant");
            }
            let q = Query::parse(text)?;
            let forward: BTreeSet<_> = self
                .live()
                .filter(|(_, doc)| q.matches(doc))
                .map(|(id, _)| id)
                .collect();
            if forward != evaluate(self, &q).into_keys().collect() {
                return Err("invariant");
            }
        }
        Ok(())
    }
    fn snapshot(&self, generation: usize) -> String {
        let mut output = format!("ARCHIVE 1 {generation}\n");
        for (i, versions) in self.history.iter().enumerate() {
            for (j, doc) in versions.iter().enumerate() {
                writeln!(
                    output,
                    "D {} {} {} {} {} {}|{}",
                    i + 1,
                    j + 1,
                    doc.live as u8,
                    doc.year,
                    doc.category,
                    doc.fields[0].raw,
                    doc.fields[1].raw
                )
                .unwrap()
            }
        }
        for (name, query) in &self.saved {
            writeln!(output, "S {name} {query}").unwrap()
        }
        let mut count = 0;
        for (term, postings) in &self.index {
            for (id, p) in postings {
                writeln!(output, "P {term} {id} {} {}", csv(&p[0]), csv(&p[1])).unwrap();
                count += 1;
            }
        }
        let hash = checksum(17, output.as_bytes());
        writeln!(
            output,
            "END {} {} {count} {hash}",
            self.revisions,
            self.saved.len()
        )
        .unwrap();
        output
    }
    pub fn publish(&mut self, directory: &Path) -> Answer<String> {
        let next = self.generation + 1;
        let snapshot = self.snapshot(next);
        let temporary = directory.join("index.tmp");
        fs::write(&temporary, snapshot).map_err(|_| "io")?;
        fs::rename(&temporary, directory.join("index.txt")).map_err(|_| "io")?;
        self.generation = next;
        Ok(format!("ok {next}"))
    }
    pub fn open(directory: &Path) -> Answer<Option<Self>> {
        let data = match fs::read_to_string(directory.join("index.txt")) {
            Ok(data) => data,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err("io"),
        };
        Self::decode(&data).map(Some).map_err(|_| "io")
    }
    fn decode(data: &str) -> Answer<Self> {
        // Rebuild the expected postings from the article section. Comparing
        // canonical bytes also checks ordering, redundant counts and hash.
        let mut lines = data.split_terminator('\n').peekable();
        let header = lines.next().ok_or("io")?;
        let generation = number(header.strip_prefix("ARCHIVE 1 ").ok_or("io")?, usize::MAX)?;
        if generation == 0 {
            return Err("io");
        }
        let mut db = Self {
            generation,
            ..Default::default()
        };
        while let Some(line) = lines.next_if(|s| s.starts_with("D ")) {
            let fields: Vec<_> = line.splitn(7, ' ').collect();
            let ["D", id, rev, live, y, category, text] = fields.as_slice() else {
                return Err("io");
            };
            let id = number(id, 100000)?;
            let rev = number(rev, 100001)?;
            if id == 0 || id > db.history.len() + 1 || id < db.history.len() {
                return Err("io");
            }
            let expected = db.history.get(id - 1).map_or(1, |c| c.len() + 1);
            if rev != expected {
                return Err("io");
            }
            let mut article = Revision::parse(y, category, text)?;
            article.live = number(live, 1)? == 1;
            db.append(id, article);
        }
        while let Some(line) = lines.next_if(|s| s.starts_with("S ")) {
            let (name, text) = line[2..].split_once(' ').ok_or("io")?;
            let key = word(name)?;
            Query::parse(text)?;
            if db.saved.insert(key, text.to_string()).is_some() {
                return Err("io");
            }
        }
        db.check()?;
        if db.snapshot(generation) != data {
            return Err("io");
        }
        Ok(db)
    }
}

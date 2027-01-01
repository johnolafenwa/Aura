use crate::client_checks::{self, Article, Manifest};
use crate::{analysis::*, archive::*, evaluate, query::*};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Write},
    path::Path,
};

struct Input<'a> {
    rest: &'a str,
}
impl<'a> Input<'a> {
    fn take(&mut self) -> Answer<&'a str> {
        let (first, rest) = self.rest.split_once(' ').unwrap_or((self.rest, ""));
        self.rest = rest;
        if first.is_empty() {
            return Err("syntax");
        }
        Ok(first)
    }
    fn finish(&self) -> Answer<()> {
        if self.rest.is_empty() {
            Ok(())
        } else {
            Err("syntax")
        }
    }
    fn value(&mut self) -> Answer<usize> {
        number(self.take()?, 1_000_000)
    }
    fn bound(&mut self, low: usize, high: usize) -> Answer<usize> {
        let n = number(self.take()?, high)?;
        if n < low {
            return Err("syntax");
        }
        Ok(n)
    }
    fn word(&mut self) -> Answer<String> {
        word(self.take()?)
    }
    fn limit(&mut self) -> Answer<usize> {
        self.bound(1, 100)
    }
    fn year(&mut self) -> Answer<usize> {
        year(self.take()?)
    }
    fn fields(&mut self) -> Answer<Fields> {
        Fields::parse(self.take()?)
    }
    fn field(&mut self) -> Answer<usize> {
        match self.fields()? {
            Fields::Title => Ok(0),
            Fields::Body => Ok(1),
            Fields::Any => Err("syntax"),
        }
    }
    fn doc(&mut self) -> Answer<Revision> {
        let y = self.take()?;
        let category = self.take()?;
        let text = self.rest;
        self.rest = "";
        Revision::parse(y, category, text)
    }
    fn query(&mut self) -> Answer<Query> {
        let source = self.rest;
        self.rest = "";
        Query::parse(source)
    }
    fn scores(&mut self, db: &Archive) -> Answer<Hits> {
        Ok(crate::scores(db, &self.query()?))
    }
    fn hits(&mut self, db: &Archive) -> Answer<Hits> {
        let q = self.query()?;
        Ok(evaluate(db, &q))
    }
}
fn saved(db: &Archive, key: &str) -> Answer<Hits> {
    let text = db.saved.get(key).ok_or("absent")?;
    Ok(evaluate(db, &Query::parse(text)?))
}
fn duplicate_groups(db: &Archive) -> String {
    let mut groups = BTreeMap::new();
    for (id, d) in db.live() {
        let key = (d.fields[0].normalized(), d.fields[1].normalized());
        groups.entry(key).or_insert_with(Vec::new).push(id);
    }
    let mut duplicates: Vec<_> = groups.into_values().filter(|ids| ids.len() > 1).collect();
    duplicates.sort_unstable_by_key(|ids| ids[0]);
    rows(duplicates.into_iter().map(csv))
}
fn vocabulary(db: &Archive, prefix: &str, frequent: bool, limit: usize) -> String {
    let mut result = vec![];
    for (name, postings) in &db.index {
        if !name.starts_with(prefix) {
            continue;
        }
        let tf = postings
            .values()
            .map(|p| p[0].len() + p[1].len())
            .sum::<usize>();
        result.push((name, postings.len(), tf));
    }
    if frequent {
        result.sort_by_key(|&(w, _, tf)| (Reverse(tf), w))
    }
    rows(
        result
            .into_iter()
            .take(limit)
            .map(|(w, n, tf)| format!("{w}:{n}:{tf}")),
    )
}
fn spelling(db: &Archive, term: &str, tolerance: usize, limit: usize) -> String {
    let mut nearby = vec![];
    for (w, p) in &db.index {
        let d = distance(w, term);
        if d <= tolerance {
            nearby.push((d, Reverse(p.len()), w))
        }
    }
    nearby.sort_unstable();
    rows(
        nearby
            .into_iter()
            .take(limit)
            .map(|(d, Reverse(df), w)| format!("{w}:{d}:{df}")),
    )
}

fn command(db: &mut Archive, dir: &Path, line: &str) -> Answer<String> {
    if line.ends_with(' ') {
        return Err("syntax");
    }
    let mut fields = Input { rest: line };
    let op = fields.take()?;
    let output = match op {
        "ADD" => {
            let article = fields.doc()?;
            db.append(db.history.len() + 1, article)
        }
        "EDIT" | "REMOVE" | "RESTORE" => {
            let id = fields.value()?;
            let rev = fields.value()?;
            db.current(id, rev)?;
            let doc = match op {
                "EDIT" => {
                    db.get(id)?;
                    fields.doc()?
                }
                "REMOVE" => {
                    let mut copy = db.get(id)?.clone();
                    copy.live = false;
                    copy
                }
                _ => db.version(id, fields.value()?)?.clone(),
            };
            fields.finish()?;
            db.append(id, doc)
        }
        "GET" => {
            let id = fields.value()?;
            db.get(id)?.display(id, db.versions(id)?.len())
        }
        "READ" => {
            let id = fields.value()?;
            let rev = fields.value()?;
            db.version(id, rev)?.display(id, rev)
        }
        "HISTORY" => {
            let revs = db.versions(fields.value()?)?;
            rows(
                revs.iter()
                    .enumerate()
                    .map(|(r, d)| format!("{}:{}:{}:{}", r + 1, d.live as u8, d.year, d.category)),
            )
        }
        "CHURN" => churn(db.versions(fields.value()?)?),
        "DIFF" | "ALIGN" => {
            let id = fields.value()?;
            let a = db.version(id, fields.value()?)?;
            let b = db.version(id, fields.value()?)?;
            if op == "ALIGN" {
                align(a, b, fields.field()?)
            } else {
                differences(a.bag(), b.bag(), None)
            }
        }
        "TOKENS" => {
            let doc = db.get(fields.value()?)?;
            let f = fields.field()?;
            rows(
                doc.fields[f]
                    .tokens
                    .iter()
                    .enumerate()
                    .map(|(i, t)| format!("{i}:{}:{}:{}", t.value, t.start, t.end)),
            )
        }
        "CHECK" => {
            db.check().map_err(|_| "invariant")?;
            "ok".into()
        }
        "STATS" => db.stats(),
        "PUBLISH" => {
            fields.finish()?;
            db.publish(dir)?
        }
        "REVERT" => {
            fields.finish()?;
            *db = Archive::open(dir)?.ok_or("empty")?;
            format!("ok {}", db.generation)
        }
        "POSTINGS" => {
            let w = fields.word()?;
            rows(
                db.index
                    .get(&w)
                    .into_iter()
                    .flatten()
                    .map(|(id, p)| format!("{id}:{}:{}", csv(&p[0]), csv(&p[1]))),
            )
        }
        "TERMS" => {
            let prefix = fields.take()?;
            let normalized = if prefix == "-" {
                String::new()
            } else {
                word(prefix)?
            };
            vocabulary(db, &normalized, false, fields.limit()?)
        }
        "FREQ" => vocabulary(db, "", true, fields.limit()?),
        "SPELL" => {
            let term = fields.word()?;
            let errors = fields.bound(0, 3)?;
            spelling(db, &term, errors, fields.limit()?)
        }
        "DUPLICATES" => duplicate_groups(db),
        "FIND" | "RUN" => {
            let name = if op == "RUN" {
                Some(fields.word()?)
            } else {
                None
            };
            let order = fields.take()?;
            let skip = fields.value()?;
            let limit = fields.limit()?;
            let hits = if let Some(name) = name {
                saved(db, &name)?
            } else {
                fields.scores(db)?
            };
            rank(db, hits, order, skip, limit)?
        }
        "COUNT" => {
            let hits = fields.scores(db)?;
            let total = hits.values().map(|h| h.score).sum::<i64>();
            format!("hits={} score={total}", hits.len())
        }
        "FACET" => {
            let key = fields.take()?;
            let limit = fields.limit()?;
            facets(db, fields.scores(db)?, key, limit)?
        }
        "TIMELINE" => {
            let start = fields.year()?;
            let end = fields.year()?;
            if end < start {
                return Err("syntax");
            }
            timeline(db, fields.scores(db)?, start, end)
        }
        "EXPLAIN" | "MARK" | "SNIP" | "PASSAGES" => {
            let id = fields.value()?;
            let doc = db.get(id)?;
            let n = match op {
                "SNIP" => fields.bound(1, 32)?,
                "PASSAGES" => fields.limit()?,
                _ => 0,
            };
            let Some(hit) = fields.hits(db)?.remove(&id) else {
                return Ok(if op == "PASSAGES" { "-" } else { "none" }.into());
            };
            match op {
                "EXPLAIN" => explain(hit),
                "MARK" => mark(doc, &hit),
                "SNIP" => snip(doc, &hit, n),
                _ => passages(doc, &hit, n),
            }
        }
        "CONCORDANCE" | "ASSOCIATES" => {
            let scope = fields.fields()?;
            let term = fields.word()?;
            let associate = op == "ASSOCIATES";
            let radius = fields.bound(associate as usize, 8)?;
            context(db, scope, &term, radius, fields.limit()?, associate)?
        }
        "NEAR" => {
            let scope = fields.fields()?;
            let left = fields.word()?;
            let right = fields.word()?;
            let gap = fields.bound(0, 32)?;
            near(db, scope, &left, &right, gap, fields.limit()?)
        }
        "PAIRS" | "NGRAM" => {
            let scope = fields.fields()?;
            let length = if op == "PAIRS" {
                2
            } else {
                fields.bound(1, 5)?
            };
            let limit = fields.limit()?;
            ngrams(db, fields.scores(db)?, scope, length, limit, op == "PAIRS")?
        }
        "RELATED" => related(db, fields.value()?, fields.limit()?)?,
        "NEIGHBORS" => neighbors(db, fields.value()?, fields.bound(1, 512)?, fields.limit()?)?,
        "CHAIN" => chain(db, fields.value()?, fields.value()?, fields.bound(1, 512)?)?,
        "CLUSTERS" => clusters(db, fields.bound(1, 512)?)?,
        "COMMON" => common(
            db.get(fields.value()?)?,
            db.get(fields.value()?)?,
            fields.limit()?,
        ),
        "SAVE" => {
            let name = fields.word()?;
            if db.saved.contains_key(&name) {
                return Err("exists");
            }
            let original = fields.rest;
            fields.query()?;
            db.saved.insert(name, original.to_string());
            "ok".into()
        }
        "DROP" => {
            let name = fields.word()?;
            fields.finish()?;
            db.saved.remove(&name).ok_or("absent")?;
            "ok".into()
        }
        "SAVED" => rows(db.saved.iter().map(|(k, v)| format!("{k}:{v}"))),
        "ALERTS" => {
            let id = fields.value()?;
            db.get(id)?;
            let mut matches = vec![];
            for name in db.saved.keys() {
                if let Some(hit) = saved(db, name)?.get(&id) {
                    matches.push(format!("{name}:{}", hit.score))
                }
            }
            rows(matches)
        }
        "COMPARE" => {
            let left = saved(db, &fields.word()?)?;
            let right = saved(db, &fields.word()?)?;
            compare(db, left, right, fields.limit()?)
        }
        "OVERLAP" => overlap(db)?,
        _ => return Err("syntax"),
    };
    fields.finish()?;
    Ok(output)
}

struct Client<'a> {
    db: Archive,
    manifest: Manifest,
    dir: &'a Path,
    seed: i64,
    requests: usize,
    matches: usize,
    hash: i64,
}
impl Client<'_> {
    fn draw(&mut self, modulus: i64) -> i64 {
        self.seed = self.seed * 48271 % 2147483647;
        self.seed % modulus
    }
    fn send(&mut self, line: &str) -> Answer<String> {
        let result = command(&mut self.db, self.dir, line)?;
        self.requests += 1;
        self.hash = checksum(checksum(self.hash, result.as_bytes()), b"\n");
        Ok(result)
    }
    fn expect(&mut self, line: &str, want: &str) -> Answer<()> {
        if self.send(line)? != want {
            return Err("unexpected reply");
        }
        Ok(())
    }
    fn find(
        &mut self,
        query: &str,
        order: &str,
        limit: usize,
        a: &str,
        b: &str,
    ) -> Answer<Vec<(usize, usize)>> {
        let response = self.send(&format!("FIND {order} 0 {limit} {query}"))?;
        if response == "-" {
            return Ok(vec![]);
        }
        let mut rows = vec![];
        let mut seen = BTreeSet::new();
        for row in response.split(';') {
            let (id, score) = row.split_once(':').ok_or("reply")?;
            let id = number(id, 100000)?;

            rows.push((id, number(score, usize::MAX)?));
            if !seen.insert(id) || seen.len() > limit {
                return Err("reply");
            }
        }
        self.manifest.page(order, a, b, &rows)?;
        Ok(rows)
    }
    fn facet(&mut self, query: &str) -> Answer<()> {
        let response = self.send(&format!("FACET category 3 {query}"))?;
        if response == "-" {
            return Ok(());
        }
        let mut seen = BTreeSet::new();
        let mut total = 0;
        for row in response.split(';') {
            let mut parts = row.split(':');
            let cat = word(parts.next().ok_or("reply")?)?;
            let n = number(parts.next().ok_or("reply")?, self.db.count)?;
            let sum = number(parts.next().ok_or("reply")?, usize::MAX)?;
            self.manifest.facet(&cat, n, sum)?;
            total += n;
            if !seen.insert(cat)
                || total > self.db.count
                || n == 0
                || seen.len() > 3
                || parts.next().is_some()
            {
                return Err("reply");
            }
        }
        Ok(())
    }
    fn count(&mut self, query: &str) -> Answer<(usize, usize)> {
        let response = self.send(&format!("COUNT {query}"))?;
        let (hits, score) = response
            .strip_prefix("hits=")
            .and_then(|s| s.split_once(" score="))
            .ok_or("reply")?;
        let n = number(hits, self.db.count)?;
        self.matches += n;
        Ok((n, number(score, usize::MAX)?))
    }
    fn run(&mut self, n: usize) -> Answer<()> {
        for i in 1..=n {
            let year = 2000 + self.draw(25);
            let category = self.draw(5);
            let mut title = vec!["Field".to_owned(), "notes".to_owned()];
            let mut body = vec!["Old".to_owned(), "road".to_owned()];
            for j in 0..24 {
                let word = format!("w{}", self.draw(128));
                if j < 4 {
                    title.push(word);
                } else {
                    body.push(word);
                }
            }
            let line = format!(
                "ADD {year} c{category} {}|{}",
                title.join(" "),
                body.join(" ")
            );
            self.manifest
                .add(Article::new(year, format!("c{category}"), title, body));
            self.expect(&line, &format!("ok {i}:1"))?;
        }
        let mut changes = 0;
        for i in (11..=n).step_by(11) {
            self.manifest.change(i, None)?;
            self.expect(&format!("REMOVE {i} 1"), &format!("ok {i}:2"))?;
            changes += 1;
        }
        for i in (13..=n).step_by(13).filter(|i| i % 11 != 0) {
            let x = i % 128;
            let title = vec!["Field".into(), "update".into(), format!("w{x}")];
            let body = vec![
                "New".into(),
                "road".into(),
                "old".into(),
                "road".into(),
                format!("w{x}"),
            ];
            self.manifest
                .change(i, Some(Article::new(2024, "c1".into(), title, body)))?;
            self.expect(
                &format!("EDIT {i} 1 2024 c1 Field update w{x}|New road old road w{x}"),
                &format!("ok {i}:2"),
            )?;
            changes += 1;
        }
        self.expect("SAVE roads \"old road\"", "ok")?;
        self.expect("SAVE recent year:2020..2024 AND category:c1", "ok")?;
        self.expect("PUBLISH", "ok 1")?;
        self.expect("REVERT", "ok 1")?;
        self.expect("CHECK", "ok")?;
        let stats = self.send("STATS")?;
        let expected = format!(
            "generation=1 ids={n} live={} versions={} words=",
            n - n / 11,
            n + changes
        );
        let (terms, tokens) = stats
            .strip_prefix(&expected)
            .and_then(|s| s.split_once(" tokens="))
            .ok_or("reply")?;
        self.manifest
            .stats(number(terms, 10000)?, number(tokens, usize::MAX)?)?;
        for _ in 0..=n / 16 {
            let a = format!("w{}", self.draw(128));
            let b = format!("w{}", self.draw(128));
            let ranked = self.find(&format!("{a} AND {b}"), "rank", 5, &a, &b)?;
            self.find(&format!("title:{a} OR body:{b}"), "newest", 3, &a, &b)?;
            let (hits, score) = self.count(&format!("\"old road\" AND {a}"))?;
            self.facet(&b)?;
            let filtered = self.find(&format!("{a} AND NOT category:c2"), "id", 4, &a, &b)?;
            client_checks::round(&ranked, filtered.len(), a == b, hits, score)?;
        }
        println!(
            "positional_search documents={n} requests={} matches={} checksum={}",
            self.requests, self.matches, self.hash
        );
        Ok(())
    }
}

fn run(args: &[String]) -> Answer<()> {
    match args {
        [mode, path, dir] if mode == "script" => {
            let directory = Path::new(dir);
            if !directory.is_dir() {
                return Err("io");
            }
            let mut db = Archive::open(directory)?.unwrap_or_default();
            let source = fs::read_to_string(path).map_err(|_| "io")?;
            let mut output = io::BufWriter::new(io::stdout().lock());
            for line in source.lines() {
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                match command(&mut db, directory, line) {
                    Ok(text) => writeln!(output, "{text}"),
                    Err("io") => return Err("io"),
                    Err(error) => writeln!(output, "error {error}"),
                }
                .map_err(|_| "io")?;
            }
            output.flush().map_err(|_| "io")
        }
        [count, dir] => {
            let n = number(count, 100000)?;
            if n == 0 {
                return Err("usage");
            }
            Client {
                db: Archive::default(),
                manifest: Manifest::default(),
                dir: Path::new(dir),
                seed: 73,
                requests: 0,
                matches: 0,
                hash: 17,
            }
            .run(n)
        }
        _ => Err("usage"),
    }
}
pub fn main() {
    if let Err(reason) = run(&std::env::args().skip(1).collect::<Vec<_>>()) {
        eprintln!("positional_search: {reason}");
        std::process::exit(1)
    }
}

use crate::archive::*;
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Span {
    pub field: usize,
    pub start: usize,
    pub end: usize,
}

#[derive(Default, Clone)]
pub struct Hit {
    pub score: i64,
    pub spans: Vec<Span>,
}
impl Hit {
    pub fn add(&mut self, other: Hit) {
        self.score += other.score;
        self.spans.extend(other.spans);
    }
}
pub type Hits = BTreeMap<usize, Hit>;

pub fn distance(word: &str, other: &str) -> usize {
    let mut row: Vec<usize> = (0..=other.len()).collect();
    for (a, left) in word.bytes().enumerate() {
        let mut previous = row[0];
        row[0] = a + 1;
        for (b, right) in other.bytes().enumerate() {
            let old = row[b + 1];
            row[b + 1] = (previous + (left != right) as usize)
                .min(row[b] + 1)
                .min(old + 1);
            previous = old;
        }
    }
    row[other.len()]
}

fn glob(pattern: &str, word: &str) -> bool {
    let (p, w) = (pattern.as_bytes(), word.as_bytes());
    let (mut i, mut j) = (0, 0);
    let mut star = None;
    while j < w.len() {
        if i < p.len() && (p[i] == b'?' || p[i] == w[j]) {
            i += 1;
            j += 1
        } else if p.get(i) == Some(&b'*') {
            i += 1;
            star = Some((i, j))
        } else if let Some((resume, start)) = star {
            i = resume;
            j = start + 1;
            star = Some((i, j));
        } else {
            return false;
        }
    }
    p[i..].iter().all(|&c| c == b'*')
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fields {
    Title,
    Body,
    Any,
}
impl Fields {
    pub fn parse(text: &str) -> Answer<Self> {
        match text {
            "title" => Ok(Self::Title),
            "body" => Ok(Self::Body),
            "any" => Ok(Self::Any),
            _ => Err("syntax"),
        }
    }
    pub fn indices(self) -> std::ops::Range<usize> {
        match self {
            Self::Title => 0..1,
            Self::Body => 1..2,
            Self::Any => 0..2,
        }
    }
}

pub enum Filter {
    All,
    Category(String),
    Years(usize, usize),
}
impl Filter {
    pub fn matches(&self, d: &Revision) -> bool {
        match self {
            Self::All => true,
            Self::Category(c) => *c == d.category,
            Self::Years(a, b) => (*a..=*b).contains(&d.year),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Pattern {
    Exact(String),
    Glob(String),
    Fuzzy(String, usize),
    Phrase(Vec<String>, usize),
}
impl Pattern {
    fn accepts(&self, term: &str) -> bool {
        match self {
            Self::Exact(w) => w == term,
            Self::Glob(pattern) => glob(pattern, term),
            Self::Fuzzy(w, n) => distance(w, term) <= *n,
            Self::Phrase(..) => false,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Atom {
    pub fields: Fields,
    pub pattern: Pattern,
    pub weight: i64,
}
impl Atom {
    fn matches(&self, d: &Revision) -> bool {
        for f in self.fields.indices() {
            let tokens = &d.fields[f].tokens;
            match &self.pattern {
                Pattern::Phrase(words, gap) => {
                    for (i, t) in tokens.iter().enumerate() {
                        if t.value != words[0] {
                            continue;
                        }
                        let mut next = 1;
                        for token in tokens.iter().skip(i + 1).take(words.len() - 1 + gap) {
                            if next == words.len() {
                                break;
                            }
                            if token.value == words[next] {
                                next += 1
                            }
                        }
                        if next == words.len() {
                            return true;
                        }
                    }
                }
                op if tokens.iter().any(|x| op.accepts(&x.value)) => return true,
                _ => {}
            }
        }
        false
    }
    fn hits_for(&self, db: &Archive, first: &str, rest: &[String], gap: usize) -> Hits {
        let mut hits = Hits::new();
        let Some(postings) = db.index.get(first) else {
            return hits;
        };
        let Some(tail) = rest
            .iter()
            .map(|s| db.index.get(s))
            .collect::<Option<Vec<_>>>()
        else {
            return hits;
        };
        for (&id, p) in postings {
            let mut result = Hit::default();
            for f in self.fields.indices() {
                'starts: for &start in &p[f] {
                    let mut end = start;
                    for more in &tail {
                        let Some(positions) = more.get(&id) else {
                            continue 'starts;
                        };
                        let row = &positions[f];
                        let pos = row.partition_point(|n| *n <= end);
                        let Some(&next) = row.get(pos) else {
                            continue 'starts;
                        };
                        end = next;
                    }
                    if end - start > rest.len() + gap {
                        continue;
                    }
                    result.spans.push(Span {
                        field: f,
                        start,
                        end,
                    });
                    result.score += if f == 0 { 3 } else { 1 };
                }
            }
            if !result.spans.is_empty() {
                hits.insert(id, result);
            }
        }
        if !hits.is_empty() {
            let factor = (1 + db.count / hits.len()) as i64 * self.weight * (1 + rest.len()) as i64;
            for hit in hits.values_mut() {
                hit.score *= factor
            }
        }
        hits
    }
    pub fn hits(&self, db: &Archive) -> Hits {
        match &self.pattern {
            Pattern::Exact(word) => self.hits_for(db, word, &[], 0),
            Pattern::Phrase(words, gap) => self.hits_for(db, &words[0], &words[1..], *gap),
            pattern => {
                let mut result = Hits::new();
                for term in db.index.keys().filter(|s| pattern.accepts(s)) {
                    for (id, hit) in self.hits_for(db, term, &[], 0) {
                        result.entry(id).or_default().add(hit);
                    }
                }
                result
            }
        }
    }
}

pub enum Query {
    Text(Atom),
    Filter(Filter),
    Not(Box<Query>),
    And(Box<Query>, Box<Query>),
    Or(Box<Query>, Box<Query>),
}
impl Query {
    pub fn parse(source: &str) -> Answer<Self> {
        Self::read(source).map_err(|_| "query")
    }
    fn read(source: &str) -> Answer<Self> {
        let mut terms = Vec::new();
        let (mut quoted, mut start) = (false, 0);
        for (i, b) in source.bytes().enumerate() {
            if b == b'"' {
                quoted = !quoted
            }
            if b == b' ' && !quoted {
                terms.push(&source[start..i]);
                start = i + 1;
            }
        }
        if quoted {
            return Err("query");
        }
        terms.push(&source[start..]);
        let mut parser = Parser {
            terms,
            at: 0,
            atoms: 0,
        };
        let query = parser.or(0)?;
        if parser.at != parser.terms.len() {
            return Err("query");
        }
        Ok(query)
    }
    pub fn matches(&self, doc: &Revision) -> bool {
        match self {
            Self::Text(a) => a.matches(doc),
            Self::Filter(f) => f.matches(doc),
            Self::Not(q) => !q.matches(doc),
            Self::And(a, b) => a.matches(doc) && b.matches(doc),
            Self::Or(a, b) => a.matches(doc) || b.matches(doc),
        }
    }
}

fn atom(text: &str) -> Answer<Query> {
    if text == "*" {
        return Ok(Query::Filter(Filter::All));
    }
    if let Some(c) = text.strip_prefix("category:") {
        return Ok(Query::Filter(Filter::Category(word(c)?)));
    }
    if let Some(y) = text.strip_prefix("year:") {
        let (a, b) = y.split_once("..").unwrap_or((y, y));
        let (low, high) = (year(a)?, year(b)?);
        if low > high {
            return Err("query");
        }
        return Ok(Query::Filter(Filter::Years(low, high)));
    }
    let (fields, base) = if let Some(x) = text.strip_prefix("title:") {
        (Fields::Title, x)
    } else if let Some(x) = text.strip_prefix("body:") {
        (Fields::Body, x)
    } else {
        (Fields::Any, text)
    };
    let (term, weight) = if let Some((word, n)) = base.split_once('^') {
        let scale = number(n, 9)?;
        if scale == 0 || word == "*" && base == text {
            return Err("query");
        }
        (word, scale as i64)
    } else {
        (base, 1)
    };
    let pattern = if let Some(start) = term.strip_prefix('"') {
        let (phrase, suffix) = start.split_once('"').ok_or("query")?;
        let gap = if suffix.is_empty() {
            0
        } else {
            number(suffix.strip_prefix('~').ok_or("query")?, 8)?
        };
        let words = phrase.split(' ').map(word).collect::<Answer<Vec<_>>>()?;
        if words.len() > 8 {
            return Err("query");
        }
        Pattern::Phrase(words, gap)
    } else if let Some((plain, n)) = term.split_once('~') {
        Pattern::Fuzzy(word(plain)?, number(n, 2)?)
    } else if term.contains(['?', '*']) {
        if term.len() > 32
            || !term
                .bytes()
                .all(|x| x.is_ascii_alphanumeric() || x == b'?' || x == b'*')
        {
            return Err("query");
        }
        Pattern::Glob(term.to_ascii_lowercase())
    } else {
        Pattern::Exact(word(term)?)
    };
    Ok(Query::Text(Atom {
        fields,
        pattern,
        weight,
    }))
}

struct Parser<'a> {
    terms: Vec<&'a str>,
    at: usize,
    atoms: usize,
}
impl Parser<'_> {
    fn accept(&mut self, term: &str) -> bool {
        if self.terms.get(self.at) == Some(&term) {
            self.at += 1;
            true
        } else {
            false
        }
    }
    fn or(&mut self, depth: usize) -> Answer<Query> {
        let mut result = self.and(depth)?;
        while self.accept("OR") {
            result = Query::Or(Box::new(result), Box::new(self.and(depth)?))
        }
        Ok(result)
    }
    fn and(&mut self, depth: usize) -> Answer<Query> {
        let mut result = self.unary(depth)?;
        while self.accept("AND") {
            result = Query::And(Box::new(result), Box::new(self.unary(depth)?))
        }
        Ok(result)
    }
    fn unary(&mut self, depth: usize) -> Answer<Query> {
        if depth > 16 {
            return Err("query");
        }
        if self.accept("NOT") {
            return Ok(Query::Not(Box::new(self.unary(depth + 1)?)));
        }
        if self.accept("(") {
            let q = self.or(depth + 1)?;
            if !self.accept(")") {
                return Err("query");
            }
            return Ok(q);
        }
        let text = *self.terms.get(self.at).ok_or("query")?;
        self.at += 1;
        self.atoms += 1;
        if self.atoms > 64 || matches!(text, ")" | "AND" | "OR") {
            return Err("query");
        }
        atom(text)
    }
}

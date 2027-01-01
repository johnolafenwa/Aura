use super::*;
use std::cmp::Ordering;

// A wildcard consuming any number of units needs one remembered retry
// point. Once the next wildcard matches, earlier ones can be forgotten.
pub(super) fn wildcard<T: PartialEq>(pattern: &[T], text: &[T], one: T, many: T) -> bool {
    let (mut i, mut j) = (0, 0);
    let mut retry = None;
    while j < text.len() {
        if pattern.get(i) == Some(&many) {
            i += 1;
            retry = Some((i, j));
        } else if pattern.get(i) == Some(&one) || pattern.get(i) == Some(&text[j]) {
            i += 1;
            j += 1;
        } else if let Some((next, last)) = retry {
            i = next;
            j = last + 1;
            retry = Some((i, j));
        } else {
            return false;
        }
    }
    pattern[i..].iter().all(|x| *x == many)
}

#[derive(Clone)]
pub(super) struct Pattern {
    pub text: String,
}
impl Pattern {
    pub fn new(s: &str) -> Answer<Self> {
        Ok(Self {
            text: topic(s, true)?.into(),
        })
    }
    pub fn matches(&self, path: &str) -> bool {
        if EXPERT {
            return fast::match_path(&self.text, path);
        }
        let p: Vec<_> = self.text.split('.').collect();
        let t: Vec<_> = path.split('.').collect();
        wildcard(&p, &t, "*", "#")
    }
}

#[derive(Clone, Copy)]
enum Field {
    Id,
    Seq,
    Priority,
    Age,
    Size,
    Producer,
    Topic,
    Key,
    Body,
}

#[derive(Clone)]
pub(super) struct Expr(Node);
#[derive(Clone)]
enum Node {
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
    Number(Field, String, i64),
    Text(Field, String, String),
}
fn compare(op: &str, order: Ordering) -> bool {
    match op {
        "=" => order.is_eq(),
        "!=" => order.is_ne(),
        "<" => order.is_lt(),
        "<=" => order.is_le(),
        ">" => order.is_gt(),
        ">=" => order.is_ge(),
        _ => unreachable!(),
    }
}

impl Expr {
    pub fn parse(words: &[&str]) -> Answer<Self> {
        let mut parser = Parser { words };
        let expr = parser.disjunction()?;
        check(parser.words.is_empty(), "filter")?;
        Ok(expr)
    }
    pub fn evaluate(&self, event: &Event, priority: i64, now: i64) -> bool {
        use Field::*;
        match &self.0 {
            Node::And(a, b) => a.evaluate(event, priority, now) && b.evaluate(event, priority, now),
            Node::Or(a, b) => a.evaluate(event, priority, now) || b.evaluate(event, priority, now),
            Node::Not(a) => !a.evaluate(event, priority, now),
            Node::Number(field, op, value) => {
                let n = match field {
                    Id => event.id,
                    Seq => event.seq,
                    Priority => priority,
                    Age => now - event.birth,
                    Size => event.body.len() as i64,
                    _ => unreachable!(),
                };
                compare(op, n.cmp(value))
            }
            Node::Text(field, op, value) => {
                let s = match field {
                    Producer => &event.producer,
                    Topic => &event.topic,
                    Key => &event.key,
                    Body => &event.body,
                    _ => unreachable!(),
                };
                match op.as_str() {
                    "PREFIX" => s.starts_with(value),
                    "SUFFIX" => s.ends_with(value),
                    "HAS" => s.contains(value),
                    "GLOB" => wildcard(value.as_bytes(), s.as_bytes(), b'?', b'*'),
                    _ => compare(op, s.cmp(value)),
                }
            }
        }
    }
}
struct Parser<'a> {
    words: &'a [&'a str],
}
impl Parser<'_> {
    fn take(&mut self, word: &str) -> bool {
        if self.words.first() == Some(&word) {
            self.words = &self.words[1..];
            true
        } else {
            false
        }
    }
    fn disjunction(&mut self) -> Answer<Expr> {
        let mut lhs = self.conjunction()?;
        while self.take("OR") {
            lhs = Expr(Node::Or(Box::new(lhs), Box::new(self.conjunction()?)));
        }
        Ok(lhs)
    }
    fn conjunction(&mut self) -> Answer<Expr> {
        let mut lhs = self.atom()?;
        while self.take("AND") {
            lhs = Expr(Node::And(Box::new(lhs), Box::new(self.atom()?)));
        }
        Ok(lhs)
    }
    fn atom(&mut self) -> Answer<Expr> {
        if self.take("NOT") {
            return Ok(Expr(Node::Not(Box::new(self.atom()?))));
        }
        if self.take("(") {
            let expr = self.disjunction()?;
            check(self.take(")"), "filter")?;
            return Ok(expr);
        }
        let [field, op, value, tail @ ..] = self.words else {
            return Err("filter");
        };
        self.words = tail;
        use Field::*;
        let field = match *field {
            "id" => Id,
            "priority" => Priority,
            "age" => Age,
            "seq" => Seq,
            "size" => Size,
            "producer" => Producer,
            "topic" => Topic,
            "key" => Key,
            "body" => Body,
            _ => return Err("filter"),
        };
        let ordinary = matches!(*op, "=" | "!=" | "<" | ">" | "<=" | ">=");
        if matches!(field, Id | Seq | Priority | Age | Size) {
            check(ordinary, "filter")?;
            Ok(Expr(Node::Number(
                field,
                (*op).into(),
                number(value).map_err(|_| "filter")?,
            )))
        } else {
            check(
                ordinary || matches!(*op, "PREFIX" | "SUFFIX" | "HAS" | "GLOB"),
                "filter",
            )?;
            check(
                (1..=256).contains(&value.len())
                    && value.bytes().all(|b| {
                        name_byte(b) || b == b'.' || (*op == "GLOB" && matches!(b, b'*' | b'?'))
                    }),
                "filter",
            )?;
            Ok(Expr(Node::Text(field, (*op).into(), (*value).into())))
        }
    }
}

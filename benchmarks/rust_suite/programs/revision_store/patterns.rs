use crate::store::*;

enum Mask {
    Star,
    Any,
    Literal(u8),
    Class(bool, Vec<(u8, u8)>),
}
impl Mask {
    fn accepts(&self, byte: u8) -> bool {
        match self {
            Self::Any => true,
            Self::Star => false,
            Self::Literal(b) => *b == byte,
            Self::Class(invert, ranges) => {
                ranges.iter().any(|&(a, b)| a <= byte && byte <= b) != *invert
            }
        }
    }
}
fn endpoint(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.')
}
fn segment(s: &str) -> Answer<Vec<Mask>> {
    let mut input = s.bytes().peekable();
    let mut masks = vec![];
    while let Some(b) = input.next() {
        masks.push(match b {
            b'*' if input.peek() != Some(&b'*') => Mask::Star,
            b'?' => Mask::Any,
            b'[' => {
                let invert = input.next_if_eq(&b'^').is_some();
                let mut ranges = vec![];
                loop {
                    let first = input.next().ok_or("pattern")?;
                    if first == b']' {
                        break;
                    }
                    if !endpoint(first) {
                        return Err("pattern");
                    }
                    let last = if input.next_if_eq(&b'-').is_some() {
                        input.next().ok_or("pattern")?
                    } else {
                        first
                    };
                    if !endpoint(last) || last < first {
                        return Err("pattern");
                    }
                    ranges.push((first, last));
                }
                if ranges.is_empty() {
                    return Err("pattern");
                }
                Mask::Class(invert, ranges)
            }
            c if endpoint(c) || c == b'-' => Mask::Literal(c),
            _ => return Err("pattern"),
        });
    }
    if masks.is_empty() {
        return Err("pattern");
    }
    Ok(masks)
}
fn match_part(masks: &[Mask], part: &str) -> bool {
    let bytes = part.as_bytes();
    let mut row = vec![false; bytes.len() + 1];
    row[0] = true;
    for mask in masks {
        if matches!(mask, Mask::Star) {
            for j in 1..row.len() {
                row[j] |= row[j - 1]
            }
        } else {
            for j in (1..row.len()).rev() {
                row[j] = row[j - 1] && mask.accepts(bytes[j - 1])
            }
            row[0] = false;
        }
    }
    row[bytes.len()]
}
struct Rule {
    include: bool,
    parts: Vec<Option<Vec<Mask>>>,
}
impl Rule {
    fn matches(&self, words: &[&str]) -> bool {
        let mut row = vec![false; words.len() + 1];
        row[0] = true;
        for part in &self.parts {
            if let Some(masks) = part {
                for j in (1..row.len()).rev() {
                    row[j] = row[j - 1] && match_part(masks, words[j - 1])
                }
                row[0] = false;
            } else {
                for j in 1..row.len() {
                    row[j] |= row[j - 1]
                }
            }
        }
        row[words.len()]
    }
}
pub struct Rules(Vec<Rule>);
impl Rules {
    pub fn parse(s: &str) -> Answer<Self> {
        let mut rules = vec![];
        for token in s.split(',') {
            let include = !token.starts_with('!');
            let mut parts = vec![];
            for pattern in token.strip_prefix('!').unwrap_or(token).split('/') {
                parts.push(if pattern == "**" {
                    None
                } else {
                    Some(segment(pattern)?)
                });
            }
            rules.push(Rule { include, parts })
        }
        Ok(Self(rules))
    }
    pub fn matches(&self, path: &str) -> bool {
        let words: Vec<_> = path.split('/').collect();
        self.0
            .iter()
            .rev()
            .find(|r| r.matches(&words))
            .is_some_and(|r| r.include)
    }
}

//! Patterns for the names of tensors, and templates for new names.

use crate::tokens::{Parsed, Wrong};
use std::iter::Peekable;
use std::str::Chars;

/// A template with a number has at most this many digits, and so has the text for it.
const MOST_DIGITS: usize = 9;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Exactly(char),
    AnyOne,
    AnyText,
    /// The place of a name in the list of names.
    Named {
        name: usize,
        digits: bool,
    },
}

#[derive(Debug, Clone)]
pub struct Pattern {
    parts: Vec<Part>,
    names: Vec<String>,
}

/// The texts of a pattern's names.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Captures<'a> {
    texts: Vec<Option<&'a str>>,
}

fn read_name(chars: &mut Peekable<Chars>) -> Parsed<String> {
    let mut name = String::new();
    while let Some(c) = chars.next_if(|&c| c == '_' || c.is_ascii_alphanumeric()) {
        name.push(c);
    }
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
        return Err(Wrong);
    }
    Ok(name)
}

impl Pattern {
    pub fn parse(text: &str) -> Parsed<Pattern> {
        let mut pattern = Pattern {
            parts: Vec::new(),
            names: Vec::new(),
        };
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            let part = match c {
                '*' => Part::AnyText,
                '?' => Part::AnyOne,
                '\\' => Part::Exactly(chars.next().ok_or(Wrong)?),
                '{' => {
                    let name = read_name(&mut chars)?;
                    let digits = chars.next_if_eq(&':').is_some();
                    if digits && chars.next() != Some('d') || chars.next() != Some('}') {
                        return Err(Wrong);
                    }
                    Part::Named {
                        name: pattern.place_of(name),
                        digits,
                    }
                }
                '}' => return Err(Wrong),
                c => Part::Exactly(c),
            };
            pattern.parts.push(part);
        }
        Ok(pattern)
    }

    fn place_of(&mut self, name: String) -> usize {
        match self.names.iter().position(|known| *known == name) {
            Some(place) => place,
            None => {
                self.names.push(name);
                self.names.len() - 1
            }
        }
    }

    pub fn has_name(&self, name: &str) -> bool {
        self.names.iter().any(|known| known == name)
    }

    pub fn is_match(&self, text: &str) -> bool {
        self.captures(text).is_some()
    }

    /// Matches a whole name. Each part takes as few characters as it can.
    pub fn captures<'a>(&self, text: &'a str) -> Option<Captures<'a>> {
        let mut texts = vec![None; self.names.len()];
        matches(&self.parts, text, &mut texts).then_some(Captures { texts })
    }

    /// The text that a name matched.
    pub fn text_of<'a>(&self, captures: &Captures<'a>, name: &str) -> Option<&'a str> {
        let place = self.names.iter().position(|known| known == name)?;
        captures.texts[place]
    }
}

fn matches<'a>(parts: &[Part], text: &'a str, texts: &mut Vec<Option<&'a str>>) -> bool {
    let Some((part, rest)) = parts.split_first() else {
        return text.is_empty();
    };
    let ends = || text.char_indices().map(|(at, c)| (at + c.len_utf8(), c));
    match *part {
        Part::Exactly(wanted) => text
            .strip_prefix(wanted)
            .is_some_and(|text| matches(rest, text, texts)),
        Part::AnyOne => {
            let mut chars = text.chars();
            chars.next().is_some() && matches(rest, chars.as_str(), texts)
        }
        Part::AnyText => {
            matches(rest, text, texts) || ends().any(|(end, _)| matches(rest, &text[end..], texts))
        }
        Part::Named { name, digits } => {
            let allowed = |c: char| if digits { c.is_ascii_digit() } else { c != '.' };
            if let Some(same) = texts[name] {
                return same.chars().all(allowed)
                    && text
                        .strip_prefix(same)
                        .is_some_and(|text| matches(rest, text, texts));
            }
            for (end, _) in ends().take_while(|&(_, c)| allowed(c)) {
                texts[name] = Some(&text[..end]);
                if matches(rest, &text[end..], texts) {
                    return true;
                }
            }
            texts[name] = None;
            false
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Piece {
    Plain(String),
    Name { name: String, added: i64 },
}

#[derive(Debug, Clone)]
pub struct Template {
    pieces: Vec<Piece>,
}

impl Template {
    /// Parses a template whose names are all known.
    pub fn parse(text: &str, is_known: impl Fn(&str) -> bool) -> Parsed<Template> {
        let mut pieces = Vec::new();
        let mut plain = String::new();
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\\' => plain.push(chars.next().ok_or(Wrong)?),
                '}' => return Err(Wrong),
                '{' => {
                    if !plain.is_empty() {
                        pieces.push(Piece::Plain(std::mem::take(&mut plain)));
                    }
                    let name = read_name(&mut chars)?;
                    if !is_known(&name) {
                        return Err(Wrong);
                    }
                    let added = read_added(&mut chars)?;
                    if chars.next() != Some('}') {
                        return Err(Wrong);
                    }
                    pieces.push(Piece::Name { name, added });
                }
                c => plain.push(c),
            }
        }
        if !plain.is_empty() {
            pieces.push(Piece::Plain(plain));
        }
        Ok(Template { pieces })
    }

    /// The text with the names filled in, or none if a number cannot be added.
    pub fn fill<'a>(&self, text_of: impl Fn(&str) -> Option<&'a str>) -> Option<String> {
        let mut filled = String::new();
        for piece in &self.pieces {
            match piece {
                Piece::Plain(text) => filled.push_str(text),
                Piece::Name { name, added: 0 } => filled.push_str(text_of(name)?),
                Piece::Name { name, added } => {
                    let sum = short_number(text_of(name)?)? + added;
                    if sum < 0 {
                        return None;
                    }
                    filled.push_str(&sum.to_string());
                }
            }
        }
        Some(filled)
    }
}

fn read_added(chars: &mut Peekable<Chars>) -> Parsed<i64> {
    let negative = match chars.next_if(|c| matches!(c, '+' | '-')) {
        Some(sign) => sign == '-',
        None => return Ok(0),
    };
    let mut digits = String::new();
    while let Some(c) = chars.next_if(char::is_ascii_digit) {
        digits.push(c);
    }
    let number = short_number(&digits).ok_or(Wrong)?;
    Ok(if negative { -number } else { number })
}

/// The number of a text of 1 to 9 digits.
pub fn short_number(text: &str) -> Option<i64> {
    let is_short = (1..=MOST_DIGITS).contains(&text.len());
    if is_short && text.bytes().all(|byte| byte.is_ascii_digit()) {
        text.parse().ok()
    } else {
        None
    }
}

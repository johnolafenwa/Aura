//! Special tokens: their names, and cutting text at them.

pub const MAX_SPECIALS: usize = 16;

pub fn is_special_name(name: &str) -> bool {
    (3..=32).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && byte != b',')
        && name.starts_with('<')
        && name.ends_with('>')
}

/// A piece of a text that was cut at its special tokens.
#[derive(Clone, Copy)]
pub enum Part<'a> {
    Text(&'a str),
    /// The place of a special token in the list the text was cut with.
    Special(usize),
}

/// Cuts `text` at the special tokens, the longest one first where several start.
pub fn split<'a, S: AsRef<str>>(text: &'a str, specials: &[S]) -> Vec<Part<'a>> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut from = 0;
    while let Some(offset) = text[from..].find('<') {
        let at = from + offset;
        let found = specials
            .iter()
            .enumerate()
            .filter(|(_, name)| text[at..].starts_with(name.as_ref()))
            .max_by_key(|(_, name)| name.as_ref().len());
        if let Some((index, name)) = found {
            parts.push(Part::Text(&text[start..at]));
            parts.push(Part::Special(index));
            start = at + name.as_ref().len();
            from = start;
        } else {
            from = at + 1;
        }
    }
    parts.push(Part::Text(&text[start..]));
    parts
}

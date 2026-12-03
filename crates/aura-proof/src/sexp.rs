//! S-expressions, as SMT-LIB writes them.

use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Sexp {
    /// A symbol, a numeral or a keyword. A `|quoted|` symbol keeps its
    /// bars, so it never meets a built-in name.
    Atom(String),
    /// A string literal, with its quotes and SMT-LIB `""` escapes.
    Str(String),
    List(Vec<Sexp>),
}

impl Sexp {
    pub fn atom(&self) -> Option<&str> {
        match self {
            Sexp::Atom(text) => Some(text),
            _ => None,
        }
    }

    pub fn list(&self) -> Option<&[Sexp]> {
        match self {
            Sexp::List(items) => Some(items),
            _ => None,
        }
    }

    /// The head symbol of a list, as in `(head ...)`.
    pub fn head(&self) -> Option<&str> {
        self.list()?.first()?.atom()
    }
}

impl fmt::Display for Sexp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Sexp::Atom(text) | Sexp::Str(text) => f.write_str(text),
            Sexp::List(items) => {
                f.write_str("(")?;
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        f.write_str(" ")?;
                    }
                    write!(f, "{item}")?;
                }
                f.write_str(")")
            }
        }
    }
}

/// How deeply lists may nest. Deeper text is not parsed: everything that
/// walks a term recurses, and must not overflow the stack.
pub const MAX_DEPTH: usize = 2_000;

/// Every top-level expression in `text`. `None` when the text is not
/// well formed or nests deeper than [`MAX_DEPTH`].
pub fn parse_all(text: &str) -> Option<Vec<Sexp>> {
    let bytes = text.as_bytes();
    let mut at = 0usize;
    let mut out = Vec::new();
    // An explicit stack: obligations can nest deeply, and the engine must
    // never overflow the thread's stack on one.
    let mut stack: Vec<Vec<Sexp>> = Vec::new();
    while at < bytes.len() {
        let byte = bytes[at];
        match byte {
            b' ' | b'\t' | b'\n' | b'\r' => at += 1,
            b';' => {
                while at < bytes.len() && bytes[at] != b'\n' {
                    at += 1;
                }
            }
            b'(' => {
                if stack.len() >= MAX_DEPTH {
                    return None;
                }
                stack.push(Vec::new());
                at += 1;
            }
            b')' => {
                let items = stack.pop()?;
                at += 1;
                push(&mut stack, &mut out, Sexp::List(items));
            }
            b'"' => {
                let start = at;
                at += 1;
                loop {
                    if at >= bytes.len() {
                        return None;
                    }
                    if bytes[at] == b'"' {
                        if at + 1 < bytes.len() && bytes[at + 1] == b'"' {
                            at += 2;
                            continue;
                        }
                        at += 1;
                        break;
                    }
                    at += 1;
                }
                push(&mut stack, &mut out, Sexp::Str(text[start..at].to_string()));
            }
            b'|' => {
                let start = at;
                at += 1;
                while at < bytes.len() && bytes[at] != b'|' {
                    at += 1;
                }
                if at >= bytes.len() {
                    return None;
                }
                at += 1;
                push(
                    &mut stack,
                    &mut out,
                    Sexp::Atom(text[start..at].to_string()),
                );
            }
            _ => {
                let start = at;
                while at < bytes.len()
                    && !matches!(
                        bytes[at],
                        b' ' | b'\t' | b'\n' | b'\r' | b'(' | b')' | b'"' | b';'
                    )
                {
                    at += 1;
                }
                push(
                    &mut stack,
                    &mut out,
                    Sexp::Atom(text[start..at].to_string()),
                );
            }
        }
    }
    if !stack.is_empty() {
        return None;
    }
    Some(out)
}

fn push(stack: &mut [Vec<Sexp>], out: &mut Vec<Sexp>, item: Sexp) {
    match stack.last_mut() {
        Some(top) => top.push(item),
        None => out.push(item),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lists_strings_and_quoted_symbols() {
        let parsed = parse_all("(assert (= |a b| \"x\"\"y\")) ; note\n(check-sat)").unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].to_string(), "(assert (= |a b| \"x\"\"y\"))");
        assert_eq!(parsed[1].head(), Some("check-sat"));
    }

    #[test]
    fn rejects_unbalanced_text() {
        assert!(parse_all("(assert (= a b)").is_none());
        assert!(parse_all("a)").is_none());
        assert!(parse_all("\"open").is_none());
        assert!(parse_all("|open").is_none());
    }

    #[test]
    fn nesting_is_limited() {
        let text = |depth: usize| format!("{}x{}", "(".repeat(depth), ")".repeat(depth));
        assert_eq!(
            parse_all(&text(MAX_DEPTH)).map(|items| items.len()),
            Some(1)
        );
        assert!(parse_all(&text(MAX_DEPTH + 1)).is_none());
    }
}

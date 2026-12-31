//! Turns the text of a document into its clean form.

/// What a code point becomes before lines and spaces are tidied.
fn replace(c: char, lowercase: bool) -> Option<char> {
    match c {
        '\n' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}' => Some('\n'),
        '\t'
        | '\u{B}'
        | '\u{C}'
        | '\u{A0}'
        | '\u{1680}'
        | '\u{2000}'..='\u{200A}'
        | '\u{202F}'
        | '\u{205F}'
        | '\u{3000}' => Some(' '),
        '\0'..='\x1F' | '\u{7F}'..='\u{9F}' | '\u{AD}' | '\u{200B}' | '\u{2060}' | '\u{FEFF}' => {
            None
        }
        _ if lowercase => Some(c.to_ascii_lowercase()),
        _ => Some(c),
    }
}

pub fn normalize(text: &str, lowercase: bool) -> String {
    let mut out = String::with_capacity(text.len());
    // Spaces and line feeds are held back until a visible character follows.
    let mut feeds = 0;
    let mut space = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' && chars.peek() == Some(&'\n') {
            continue;
        }
        match replace(c, lowercase) {
            None => {}
            Some('\n') => {
                feeds += 1;
                space = false;
            }
            Some(' ') => space = true,
            Some(c) => {
                if !out.is_empty() {
                    if feeds > 0 {
                        out.push_str(if feeds == 1 { "\n" } else { "\n\n" });
                    } else if space {
                        out.push(' ');
                    }
                }
                feeds = 0;
                space = false;
                out.push(c);
            }
        }
    }
    out
}

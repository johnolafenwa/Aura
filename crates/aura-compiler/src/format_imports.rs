use std::collections::BTreeMap;

use crate::lexer::{Token, TokenKind};

/// Reorders runs of adjacent single-line top-level imports. A comment,
/// blank line, or multi-line import delimits a run.
pub(super) fn sorted(source: &str, tokens: &[Token]) -> Option<String> {
    let mut imports = BTreeMap::new();
    let mut depth = 0usize;
    let mut statement_start = true;
    for (index, token) in tokens.iter().enumerate() {
        match &token.kind {
            TokenKind::Newline => statement_start = true,
            TokenKind::Indent => depth += 1,
            TokenKind::Dedent => depth = depth.saturating_sub(1),
            TokenKind::KwImport | TokenKind::KwFrom if depth == 0 && statement_start => {
                statement_start = false;
                let statement = tokens[index + 1..]
                    .iter()
                    .take_while(|part| part.kind != TokenKind::Newline)
                    .collect::<Vec<_>>();
                if statement
                    .iter()
                    .any(|part| part.span.line != token.span.line)
                {
                    continue;
                }
                let path = statement.iter().map_while(|part| match &part.kind {
                    TokenKind::Identifier(name) => Some(name.as_str()),
                    TokenKind::Dot => Some("."),
                    _ => None,
                });
                imports.insert(token.span.line - 1, path.collect::<String>());
            }
            _ => statement_start = false,
        }
    }

    let mut lines = source.split('\n').collect::<Vec<_>>();
    imports.retain(|&line, _| {
        !lines[line].contains('#')
            && !line
                .checked_sub(1)
                .is_some_and(|previous| lines[previous].trim_start().starts_with('#'))
    });
    let mut imports = imports.into_iter().peekable();
    let mut changed = false;
    while let Some((start, first_path)) = imports.next() {
        let mut run = vec![(first_path, lines[start])];
        while imports
            .peek()
            .is_some_and(|(line, _)| *line == start + run.len())
        {
            let (line, path) = imports.next().expect("the import was just peeked");
            run.push((path, lines[line]));
        }
        if !run.is_sorted_by(|left, right| left.0 <= right.0) {
            run.sort_by(|left, right| left.0.cmp(&right.0));
            for (offset, (_, line)) in run.into_iter().enumerate() {
                lines[start + offset] = line;
            }
            changed = true;
        }
    }
    changed.then(|| lines.join("\n"))
}

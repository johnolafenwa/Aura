//! Finish checker suggestions against written tokens, then apply one snapshot.
use crate::diag::PendingFix;
use crate::lexer::{lex, TokenKind as Kind};
use crate::{Diagnostic, Span};

/// Complete source-dependent edits for one diagnostic in its own file.
/// A generated span or an absent source token cannot justify an edit.
pub fn suggest_fixes(source: &str, diagnostic: &mut Diagnostic) {
    let Some(fix) = diagnostic.pending_fix.take() else {
        return;
    };
    if let Some((start, end, replacement)) = diagnostic
        .span
        .and_then(|span| suggestion(source, span, fix))
    {
        diagnostic.edits.push(crate::diag::DiagnosticEdit {
            start,
            end,
            replacement,
            applicability: "machine-applicable".into(),
        });
    }
}

type Edit = (Span, Span, String);

fn suggestion(source: &str, span: Span, fix: PendingFix) -> Option<Edit> {
    let tokens = lex(source).ok()?;
    let location = match fix {
        PendingFix::ExtraArgument(extra) => extra,
        _ => span,
    };
    let index = tokens.iter().position(|token| {
        token.span == location && !matches!(token.kind, Kind::Indent | Kind::Dedent)
    })?;
    let newline = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    match fix {
        PendingFix::Name(name, replacement) => {
            if tokens[index].kind != Kind::Identifier(name.clone()) {
                return None;
            }
            if tokens.get(index + 1)?.kind == Kind::Dot {
                let Kind::Identifier(member) = &tokens.get(index + 2)?.kind else {
                    return None;
                };
                // Only a known, qualified standard library member justifies
                // adding an import. Never add FFI access automatically.
                if name == "mem" {
                    return None;
                }
                let namespace =
                    crate::builtin_modules::builtin_module_namespace(std::slice::from_ref(&name))?;
                if !(namespace.functions.contains_key(member)
                    || namespace.constants.contains_key(member)
                    || namespace.classes.contains_key(member)
                    || namespace.enums.contains_key(member))
                {
                    return None;
                }
                let mut iter = tokens
                    .iter()
                    .skip_while(|token| token.kind == Kind::Newline)
                    .peekable();
                if matches!(iter.peek()?.kind, Kind::TripleStringLiteral(_)) {
                    iter.next();
                }
                let line = iter.find(|token| token.kind != Kind::Newline)?.span.line;
                let start = Span::new(line, 1);
                return Some((start, start, format!("import {name}{newline}")));
            }
            Some((
                span,
                Span::new(span.line, span.column + name.len()),
                replacement?,
            ))
        }
        PendingFix::Rebind(name) => {
            // Look up the first direct local declaration in the enclosing
            // function. A parameter or a destructured binding needs review.
            let module = crate::parse_source(source).ok()?;
            let function = module.items.iter().rev().find_map(|item| match item {
                crate::ast::Item::Function(f) if f.span.line < span.line => Some(f),
                _ => None,
            })?;
            if function.params.iter().any(|param| param.name == name) {
                return None;
            }
            let start = function.body.iter().find_map(|stmt| match stmt {
                crate::ast::Stmt::Assign(assign) if !assign.mutable && assign.span.line < span.line
                    && matches!(&assign.target, crate::ast::AssignTarget::Name(target) if *target == name) => Some(assign.span),
                _ => None,
            })?;
            let line = source.lines().nth(start.line.checked_sub(1)?)?;
            line.get(start.column.checked_sub(1)?..)?
                .strip_prefix(&name)?;
            Some((start, start, "mut ".into()))
        }
        PendingFix::ReturnType(ty) => {
            let module = crate::parse_source(source).ok()?;
            let function = module.items.iter().find_map(|item| match item {
                crate::ast::Item::Function(f) if f.return_type.span == f.span &&
                    f.body.iter().any(|stmt| matches!(stmt, crate::ast::Stmt::Return(ret) if ret.span == span)) => Some(f),
                _ => None,
            })?;
            let colon = tokens
                .iter()
                .skip_while(|t| t.span != function.span)
                .take_while(|t| t.kind != Kind::Newline)
                .last()?;
            if colon.kind != Kind::Colon || function.name == "main" {
                return None;
            }
            Some((colon.span, colon.span, format!(" -> {ty}")))
        }
        PendingFix::MatchArms(arms) => {
            let mut depth = 0;
            let mut case = None;
            let mut body = None;
            for token in &tokens[index + 1..] {
                match token.kind {
                    Kind::Indent => depth += 1,
                    Kind::Dedent if depth == 1 => {
                        let previous = token.span.line.checked_sub(1)?;
                        let text = source.lines().nth(previous.checked_sub(1)?)?;
                        let end = Span::new(previous, text.len() + 1);
                        let indent = " ".repeat(case?);
                        let inner = " ".repeat(body?);
                        let mut replacement = String::new();
                        for arm in arms {
                            replacement.push_str(&format!(
                                "{newline}{indent}case {arm}:{newline}{inner}pass"
                            ));
                        }
                        return Some((end, end, replacement));
                    }
                    Kind::Dedent => depth -= 1,
                    Kind::KwCase if depth == 1 => case = Some(token.span.column - 1),
                    Kind::Newline => (),
                    _ if depth == 2 && body.is_none() => body = Some(token.span.column - 1),
                    _ => (),
                }
            }
            None
        }
        PendingFix::ExtraArgument(extra) => {
            // Removing a call or another expression could drop side effects.
            if !matches!(
                tokens[index].kind,
                Kind::IntLiteral(_)
                    | Kind::FloatLiteral(_)
                    | Kind::BoolLiteral(_)
                    | Kind::StringLiteral(_)
            ) {
                return None;
            }
            let before = tokens.get(index.checked_sub(1)?)?;
            let after = tokens.get(index + 1)?;
            if after.kind != Kind::RParen
                || before.span.line != extra.line
                || after.span.line != extra.line
            {
                return None;
            }
            let start = match before.kind {
                Kind::Comma => before.span,
                Kind::LParen => extra,
                _ => return None,
            };
            Some((start, after.span, String::new()))
        }
    }
}

/// Distinct imports can share an insertion point. Other replacements
/// at that point may express alternatives, so leave them for review.
fn module_import(text: &str) -> bool {
    let Some(name) = text
        .strip_prefix("import ")
        .and_then(|tail| tail.strip_suffix('\n'))
    else {
        return false;
    };
    let name = name.strip_suffix('\r').unwrap_or(name);
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// Apply machine-applicable edits belonging to one file. Coordinates refer
/// to the unchanged input. Ignore invalid ranges and overlapping groups.
pub fn apply_fixes(source: &str, diagnostics: &[Diagnostic]) -> String {
    let starts: Vec<_> = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let offset = |span: Span| {
        let start = *starts.get(span.line.checked_sub(1)?)?;
        let end = starts.get(span.line).map_or(source.len(), |next| next - 1);
        let end = if source[start..end].ends_with('\r') {
            end - 1
        } else {
            end
        };
        let index = start.checked_add(span.column.checked_sub(1)?)?;
        (index <= end && source.is_char_boundary(index)).then_some(index)
    };
    let mut changes: Vec<_> = diagnostics
        .iter()
        .flat_map(|error| &error.edits)
        .filter(|edit| edit.applicability == "machine-applicable")
        .filter_map(|edit| {
            let start = offset(edit.start)?;
            let end = offset(edit.end)?;
            (start <= end).then_some((start, end, edit.replacement.as_str()))
        })
        .collect();
    changes.sort_unstable();
    changes.dedup();
    let mut output = String::new();
    let mut cursor = 0;
    let mut edits = changes.into_iter().peekable();
    while let Some((start, mut end, replacement)) = edits.next() {
        let mut conflict = false;
        let mut imports = String::new();
        while let Some((_, next_end, text)) = edits.next_if(|next| next.0 < end || next.0 == start)
        {
            if start == end
                && next_end == start
                && module_import(replacement)
                && module_import(text)
            {
                imports.push_str(text);
            } else {
                conflict = true;
            }
            end = end.max(next_end);
        }
        if !conflict {
            output.push_str(&source[cursor..start]);
            output.push_str(replacement);
            output.push_str(&imports);
            cursor = end;
        }
    }
    output.push_str(&source[cursor..]);
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{check_source, Diagnostic, Span};

    fn fix(source: &str) -> String {
        let mut error = check_source(source).expect_err("invalid before editing");
        suggest_fixes(source, &mut error);
        apply_fixes(source, &[error])
    }

    #[test]
    fn fixes_round_trip() {
        let mut failures = Vec::new();
        for (source, expected) in [
            ("def main():\n    print(math.pi)\n", "import math\n"),
            ("def main():\n    items = [1]\n    items.append(2)\n", "mut items = [1]"),
            ("def empty():\n    pass\n\ndef main():\n    empty(42)\n", "    empty()"),
            ("def label():\n    return \"hello\"\n\ndef main():\n    print(label())\n", "label() -> str:"),
            ("def main():\n    print(math.sqrt(4.0))\n", "import math\n"),
            ("def main():\n    count = 1\n    print(cout)\n", "print(count)"),
            ("def main():\n    pritn(42)\n", "print(42)"),
            ("def main():\n    print(True)\n", "print(true)"),
            ("def main():\n    print(False)\n", "print(false)"),
            ("def main():\n    n = 1\n    n += 2\n", "mut n = 1"),
            ("def square(n: int64) -> int64:\n    return n * n\n\ndef main():\n    print(square(2, 2))\n", "square(2)"),
            ("def answer():\n    return 42\n\ndef main():\n    print(answer())\n", "answer() -> int64:"),
            ("def main():\r\n    match true:\r\n        case true:\r\n            pass\r\n    print(1)\r\n", "case false:\r\n            pass\r\n    print"),
            ("enum Color:\n    Red\n    Blue\n\ndef main():\n    match Color.Red:\n        case Color.Red:\n            pass", "case Color.Blue:\n            pass"),
        ] {
            let output = fix(source);
            if !output.contains(expected) || check_source(&output).is_err() {
                failures.push((source, expected, output));
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    #[test]
    fn no_ambiguous_or_destructive_fix() {
        for source in [
            "def main():\n    count = 1\n    mount = 2\n    print(dount)\n",
            "def main():\n    print(math.no_such_member)\n",
            "def main() -> int32:\n    match true:\n        case true:\n            return 1\n",
            "def answer() -> None:\n    return 42\n\ndef main():\n    pass\n",
            "def f():\n    pass\n\ndef main():\n    f(f())\n",
        ] {
            let mut error = check_source(source).unwrap_err();
            suggest_fixes(source, &mut error);
            assert_eq!(apply_fixes(source, &[error]), source);
        }
    }

    #[test]
    fn require_written_tokens_for_suggested_edits() {
        use PendingFix::*;
        for (source, line, col, fix) in [
            ("print(1)", 1, 1, Name("pritn".into(), Some("print".into()))),
            ("mem.read(0)", 1, 1, Name("mem".into(), None)),
            ("math.0", 1, 1, Name("math".into(), None)),
            ("def f(n: int64):\n    n = 1", 2, 5, Rebind("n".into())),
            (
                "def main():\n    return 1",
                2,
                5,
                ReturnType("int64".into()),
            ),
            ("f(1,\n  2)", 2, 3, ExtraArgument(Span::new(2, 3))),
            ("f(1 + 2)", 1, 7, ExtraArgument(Span::new(1, 7))),
        ] {
            assert!(
                suggestion(source, Span::new(line, col), fix).is_none(),
                "{source}"
            );
        }
        let source = "\"\"\"Module docs.\"\"\"\n\ndef main():\n    print(math.pi)\n";
        let import = suggestion(source, Span::new(4, 11), Name("math".into(), None)).unwrap();
        assert_eq!(
            import,
            (Span::new(3, 1), Span::new(3, 1), "import math\n".into())
        );
    }

    #[test]
    fn only_combine_independent_imports() {
        let start = Span::new(1, 1);
        let insert = |text| Diagnostic::new("test").with_edit(start, start, text);
        let source = "def main():\n    pass\n";
        let imports = [
            insert("import math\n"),
            insert("import fs\n"),
            insert("import math\n"),
        ];
        assert_eq!(
            apply_fixes(source, &imports),
            format!("import fs\nimport math\n{source}")
        );
        for other in ["mut ", "import \n", "import fs", "import fs\nprint(0)\n"] {
            assert_eq!(
                apply_fixes(source, &[insert("import math\n"), insert(other)]),
                source
            );
        }
    }

    #[test]
    fn respects_byte_offsets_crlf_and_conflicts() {
        let span = |col| Span::new(2, col);
        let edit = |from, to, text| Diagnostic::new("test").with_edit(span(from), span(to), text);
        let mut manual = edit(8, 9, "manual");
        manual.edits[0].applicability = "maybe-incorrect".into();
        let changes = [
            edit(3, 4, "alpha"),
            edit(3, 4, "alpha"),
            edit(4, 6, "x"),
            edit(5, 7, "y"),
            edit(7, 7, "!"),
            edit(1, 2, "split unicode"),
            edit(0, 1, "invalid"),
            edit(9, 8, "reversed"),
            edit(10, 11, "past end"),
            manual,
        ];
        assert_eq!(
            apply_fixes("one\r\néabcdef\r\n", &changes),
            "one\r\néalphabcd!ef\r\n"
        );
    }
}

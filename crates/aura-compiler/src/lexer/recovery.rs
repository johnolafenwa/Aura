use super::*;

/// Re-lex only on failure. Remove a whole logical statement so a pending
/// delimiter, string or layout island cannot leak into a later suite.
pub(crate) fn lex_recovering(source: &str, limit: usize) -> (Vec<Token>, Vec<Diagnostic>) {
    let mut start = 0;
    let mut diagnostics = Vec::new();
    let mut input = std::borrow::Cow::Borrowed(source);
    loop {
        let error = match lex_tracking_statement(&input, &mut start) {
            Ok(tokens) => return (tokens, diagnostics),
            Err(error) => error,
        };
        let mut lines: Vec<_> = input.lines().collect();
        let line = lines[start];
        let indent = line.len() - line.trim_start_matches(' ').len();
        let empty = line.trim().is_empty() || line.trim_start().starts_with('#');
        let placeholder = format!("{}pass", &line[..indent]);
        // Keep an otherwise empty suite open. A bad dedent must be dropped
        // entirely, since keeping its indentation repeats the same failure.
        let bad_indent = indent > 0 && error.span == Some(Span::new(start + 1, 1));
        lines[start] = if indent == 0 || empty || bad_indent {
            ""
        } else {
            &placeholder
        };
        let continuation = error.span.is_some_and(|s| s.line > start + 1);
        diagnostics.push(error);
        if diagnostics.len() >= limit {
            lines.truncate(start + 1);
        } else if !empty && !bad_indent {
            for child in &mut lines[start + 1..] {
                if child.trim().is_empty() || child.trim_start().starts_with('#') {
                    continue;
                }
                if child.len() - child.trim_start_matches(' ').len() <= indent {
                    if continuation && child.trim_start().starts_with([')', ']', '}']) {
                        *child = "";
                    }
                    break;
                }
                *child = "";
            }
        }
        let mut repaired = lines.join("\n");
        if input.ends_with('\n') {
            repaired.push('\n');
        }
        input = std::borrow::Cow::Owned(repaired);
    }
}

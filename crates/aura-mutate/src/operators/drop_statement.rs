use aura_compiler::ast::{Expr, ExprKind, Stmt, YIELD_MARKER};

use super::{Edits, Site};

pub(crate) const ID: &str = "drop-stmt";

pub(crate) fn visit(site: &Site<'_>, edits: &mut Edits<'_>) {
    let Site::Stmt(statement) = site else {
        return;
    };
    match statement {
        Stmt::Assign(_) | Stmt::Destructure(_) | Stmt::Break(_) | Stmt::Continue(_) => {}
        Stmt::Expr(stmt) if stmt.discarded || is_call(&stmt.expr) => {}
        _ => return,
    }

    let Some(mut range) = edits.statement(statement) else {
        return;
    };
    // The assignment span starts at the target, after the optional `mut`.
    if matches!(statement, Stmt::Assign(assign) if assign.mutable) {
        let prefix = edits.source()[..range.start].trim_end_matches(' ');
        let Some(indent) = prefix.strip_suffix("mut") else {
            return;
        };
        range.start = indent.len();
    }

    // A placeholder leaves a valid suite when this is its only statement.
    edits.replace(range, "pass");
}

fn is_call(expression: &Expr) -> bool {
    match &expression.kind {
        ExprKind::Call { callee, .. } => {
            !matches!(&callee.kind, ExprKind::Name(name) if name == YIELD_MARKER)
        }
        ExprKind::Group(inner) | ExprKind::Try(inner) => is_call(inner),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::ID;
    use crate::{generate, Mutant, Selection};

    fn mutants(source: &str) -> Vec<Mutant> {
        generate(
            Path::new("drop_statement.au"),
            source,
            &Selection {
                operators: vec![ID.to_owned()],
                ..Selection::default()
            },
        )
        .unwrap()
    }

    #[test]
    fn replaces_an_entire_statement_and_keeps_crlf_and_comments() {
        let source = concat!(
            "def adjust(xs: mut list[int64], n: int64):\r\n",
            "    requires n >= 0\r\n",
            "    ensures len(xs) >= 0\r\n",
            "    mut current = n\r\n",
            "    current += 1\r\n",
            "    first, second = (current, n)\r\n",
            "    xs.append(\r\n",
            "        first\r\n",
            "    )  # café\r\n",
            "    _ = record(second)\r\n",
            "    (record(current))\r\n",
            "    while current < 5:\r\n",
            "        invariant current >= 0\r\n",
            "        if current == n:\r\n",
            "            break  # stop\r\n",
            "        continue\r\n",
            "    assert record(current) == 0\r\n",
            "    return\r\n",
        );
        let mutants = mutants(source);
        assert_eq!(mutants.len(), 8);
        for original in [
            "mut current = n",
            "current += 1",
            "first, second = (current, n)",
            "xs.append(\r\n        first\r\n    )",
            "_ = record(second)",
            "(record(current))",
            "break",
            "continue",
        ] {
            let mutant = mutants
                .iter()
                .find(|mutant| mutant.original == original)
                .unwrap_or_else(|| panic!("no drop for {original:?}: {mutants:?}"));
            assert_eq!(mutant.replacement, "pass");
            let edited = mutant.apply(source);
            assert_eq!(edited, source.replacen(original, "pass", 1));
            aura_compiler::parse_source(&edited).unwrap();
        }
    }

    #[test]
    fn leaves_non_call_expressions_and_contract_text_alone() {
        let source = concat!(
            "@decorate(record(0))\n",
            "def f(x: int64) -> int64:\n",
            "    requires record(x) >= 0\n",
            "    ensures result == record(x)\n",
            "    assert record(x) >= 0\n",
            "    x + 1\n",
            "    return record(x)\n",
        );
        assert!(mutants(source).is_empty());
    }
}

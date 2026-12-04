use aura_compiler::ast::{BinaryOp, ExprKind, UnaryOp};

use super::{Edits, Site};

pub(crate) const ID: &str = "boolean";

pub(crate) fn visit(site: &Site<'_>, edits: &mut Edits<'_>) {
    match site {
        Site::Condition(expr) => {
            if let Some(range) = edits.expression(expr) {
                edits.replace(range.clone(), "true");
                edits.replace(range, "false");
            }
        }
        Site::Expr(expr) => match &expr.kind {
            ExprKind::Binary { op, left, right } => {
                let (original, replacement) = match op {
                    BinaryOp::And => ("and", "or"),
                    BinaryOp::Or => ("or", "and"),
                    _ => return,
                };
                if let Some(range) = edits.binary_operator(left, right, original) {
                    edits.replace(range, replacement);
                }
            }
            ExprKind::Unary {
                op: UnaryOp::Not, ..
            } => {
                if let Some(mut range) = edits
                    .token(expr.span)
                    .filter(|range| edits.text(range.clone()) == "not")
                {
                    range.end += edits.source()[range.end..]
                        .bytes()
                        .take_while(|byte| matches!(byte, b' ' | b'\t'))
                        .count();
                    edits.replace(range, "");
                }
            }
            _ => {}
        },
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::{generate, Mutant, Selection};

    fn boolean_mutants(source: &str) -> Vec<Mutant> {
        generate(
            Path::new("boolean.au"),
            source,
            &Selection {
                operators: vec!["boolean".to_owned()],
                ..Selection::default()
            },
        )
        .unwrap()
    }

    #[test]
    fn swaps_short_circuit_operators_and_drops_not() {
        let source = concat!(
            "def either(x: bool, y: bool, z: bool) -> bool:\n",
            "    ensures result == ((x and not y) or z)\n",
            "    return (x and not y) or z  # keep this\n",
        );
        let mutants = boolean_mutants(source);
        assert_eq!(mutants.len(), 3);
        for (original, replacement, body) in [
            ("and", "or", "(x or not y) or z"),
            ("or", "and", "(x and not y) and z"),
            ("not ", "", "(x and y) or z"),
        ] {
            let mutant = mutants
                .iter()
                .find(|mutant| mutant.original == original && mutant.replacement == replacement)
                .unwrap();
            assert_eq!(mutant.line, 3);
            assert_eq!(
                mutant.apply(source),
                source.replace(
                    "    return (x and not y) or z",
                    &format!("    return {body}"),
                )
            );
        }
    }

    #[test]
    fn replaces_executable_conditions_and_preserves_protected_text() {
        let source = concat!(
            "@decorate(true or false)\r\n",
            "def choose(x: bool, y: bool) -> bool:\r\n",
            "    requires x or y\r\n",
            "    ensures result or not x\r\n",
            "    assert x or y\r\n",
            "    while x:  # protége\r\n",
            "        invariant x and not y\r\n",
            "        if y and not x:\r\n",
            "            return x if y else false\r\n",
            "        elif not y:\r\n",
            "            break\r\n",
            "    return false\r\n",
        );
        let mutants = boolean_mutants(source);
        assert!(mutants
            .iter()
            .all(|mutant| [6, 8, 9, 10].contains(&mutant.line)));
        for (line, pattern, condition) in [
            (6, "while x:", "x"),
            (8, "if y and not x:", "y and not x"),
            (9, "if y else", "y"),
            (10, "elif not y:", "not y"),
        ] {
            for replacement in ["true", "false"] {
                let mutant = mutants
                    .iter()
                    .find(|mutant| {
                        mutant.line == line
                            && mutant.original == condition
                            && mutant.replacement == replacement
                    })
                    .unwrap();
                assert_eq!(
                    mutant.apply(source),
                    source.replace(pattern, &pattern.replacen(condition, replacement, 1))
                );
            }
        }
    }

    #[test]
    fn replaces_match_guards_and_comprehension_filters() {
        let source = concat!(
            "def collect(x: bool) -> list[bool]:\n",
            "    ensures len(result) <= 1\n",
            "    match x:\n",
            "        case _ if x and not false:\n",
            "            return [item for item in [x] if item]\n",
            "        case _:\n",
            "            return []\n",
        );
        let mutants = boolean_mutants(source);
        for (line, condition) in [(4, "x and not false"), (5, "item")] {
            for replacement in ["true", "false"] {
                assert!(mutants.iter().any(|mutant| {
                    mutant.line == line
                        && mutant.original == condition
                        && mutant.replacement == replacement
                }));
            }
        }
    }
}

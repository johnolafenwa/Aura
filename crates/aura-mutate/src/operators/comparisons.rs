use std::ops::Range;

use aura_compiler::ast::{BinaryOp, ExprKind};

use super::{Edits, Site};

pub(crate) const ID: &str = "cmp-flip";

pub(crate) fn visit(site: &Site<'_>, edits: &mut Edits<'_>) {
    let Site::Expr(expr) = site else {
        return;
    };
    match &expr.kind {
        ExprKind::Binary { op, left, right } => {
            if let Some(comparison) = comparison(*op) {
                if let Some(range) = edits.binary_operator(left, right, comparison.spelling) {
                    comparison.replace(range, edits);
                }
            }
        }
        ExprKind::CompareChain { links, .. } => {
            for link in links {
                let Some(comparison) = link.op.as_binary_op().and_then(comparison) else {
                    continue;
                };
                if let Some(range) = edits.token(link.op_span) {
                    comparison.replace(range, edits);
                }
            }
        }
        _ => {}
    }
}

struct Comparison {
    spelling: &'static str,
    alternatives: &'static [&'static str],
}

impl Comparison {
    fn replace(&self, range: Range<usize>, edits: &mut Edits<'_>) {
        for &alternative in self.alternatives {
            edits.replace(range.clone(), alternative);
        }
    }
}

fn comparison(op: BinaryOp) -> Option<Comparison> {
    let (spelling, alternatives): (&str, &[&str]) = match op {
        BinaryOp::Less => ("<", &["<=", ">", ">="]),
        BinaryOp::LessEq => ("<=", &["<", ">", ">="]),
        BinaryOp::Greater => (">", &["<", "<=", ">="]),
        BinaryOp::GreaterEq => (">=", &["<", "<=", ">"]),
        BinaryOp::Eq => ("==", &["!="]),
        BinaryOp::NotEq => ("!=", &["=="]),
        _ => return None,
    };
    Some(Comparison {
        spelling,
        alternatives,
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::ID;
    use crate::{generate, Mutant, Selection};

    fn comparison_mutants(source: &str) -> Vec<Mutant> {
        generate(
            Path::new("comparisons.au"),
            source,
            &Selection {
                operators: vec![ID.to_owned()],
                ..Selection::default()
            },
        )
        .unwrap()
    }

    #[test]
    fn flips_each_comparison_and_includes_its_logical_negation() {
        for (operator, negation, alternatives) in [
            ("<", ">=", &["<=", ">", ">="][..]),
            ("<=", ">", &["<", ">", ">="][..]),
            (">", "<=", &["<", "<=", ">="][..]),
            (">=", "<", &["<", "<=", ">"][..]),
            ("==", "!=", &["!="][..]),
            ("!=", "==", &["=="][..]),
        ] {
            let source = format!(
                "def ordered(x: int64, y: int64) -> bool:\n    ensures result == (x {operator} y)\n    return x {operator} y\n"
            );
            let mutants = comparison_mutants(&source);
            let mut replacements = mutants
                .iter()
                .map(|mutant| mutant.replacement.as_str())
                .collect::<Vec<_>>();
            replacements.sort_unstable();
            assert_eq!(replacements, alternatives);
            let mutant = mutants
                .iter()
                .find(|mutant| mutant.replacement == negation)
                .unwrap_or_else(|| panic!("missing negation of {operator}"));
            assert_eq!(mutant.original, operator);
            assert_eq!((mutant.line, mutant.column), (3, 14));
            assert_eq!(
                mutant.apply(&source),
                format!(
                    "def ordered(x: int64, y: int64) -> bool:\n    ensures result == (x {operator} y)\n    return x {negation} y\n"
                )
            );
        }
    }

    #[test]
    fn edits_each_chain_link_without_touching_contracts() {
        let source = concat!(
            "@decorate(1 < 2)\r\n",
            "def bounded(x: int64) -> bool:\r\n",
            "    requires x >= 0\r\n",
            "    ensures result == (0 < x <= 9)\r\n",
            "    assert x >= 0\r\n",
            "    while false:\r\n",
            "        invariant x >= 0\r\n",
            "        break\r\n",
            "    return 0 < x <= 9  # chaîne\r\n",
        );
        let mutants = comparison_mutants(source);
        assert!(mutants.iter().all(|mutant| mutant.line == 9));
        for (column, operator, replacement, after) in [
            (14, "<", ">=", "    return 0 >= x <= 9"),
            (18, "<=", ">", "    return 0 < x > 9"),
        ] {
            let mutant = mutants
                .iter()
                .find(|mutant| mutant.column == column && mutant.replacement == replacement)
                .unwrap();
            assert_eq!(mutant.original, operator);
            assert_eq!(
                mutant.apply(source),
                source.replace("    return 0 < x <= 9", after)
            );
        }
    }
}

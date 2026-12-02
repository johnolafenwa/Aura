use aura_compiler::ast::{AssignStmt, BinaryOp, Expr, ExprKind, Stmt};

use super::{Edits, Site};

pub(crate) const ID: &str = "arith-swap";

pub(crate) fn visit(site: &Site<'_>, edits: &mut Edits<'_>) {
    match site {
        Site::Expr(expr) => match &expr.kind {
            ExprKind::Binary { op, left, right } => {
                let Some((operator, replacement)) = arithmetic(*op) else {
                    return;
                };
                if let Some(range) = edits.binary_operator(left, right, operator) {
                    edits.replace(range, replacement);
                }
            }
            ExprKind::Call { callee, .. } => swap_min_max(callee, edits),
            _ => {}
        },
        Site::Stmt(Stmt::Assign(assign)) => swap_compound(assign, edits),
        _ => {}
    }
}

fn arithmetic(op: BinaryOp) -> Option<(&'static str, &'static str)> {
    match op {
        BinaryOp::Add => Some(("+", "-")),
        BinaryOp::Sub => Some(("-", "+")),
        BinaryOp::Mul => Some(("*", "//")),
        BinaryOp::FloorDiv => Some(("//", "*")),
        _ => None,
    }
}

fn swap_compound(assign: &AssignStmt, edits: &mut Edits<'_>) {
    let Some((operator, replacement)) = assign.op.and_then(arithmetic) else {
        return;
    };
    let Some(value) = edits.expression(&assign.value) else {
        return;
    };
    let prefix = edits.source()[..value.start].trim_end();
    let spelling = format!("{operator}=");
    if let Some(lhs) = prefix.strip_suffix(&spelling) {
        edits.replace(lhs.len()..prefix.len(), format!("{replacement}="));
    }
}

fn swap_min_max(callee: &Expr, edits: &mut Edits<'_>) {
    let name = match &callee.kind {
        ExprKind::Name(name) | ExprKind::Member { field: name, .. } => name,
        _ => return,
    };
    let replacement = match name.as_str() {
        "min" => "max",
        "max" => "min",
        _ => return,
    };
    if let Some(range) = edits
        .token(callee.span)
        .filter(|range| edits.text(range.clone()) == name)
    {
        edits.replace(range, replacement);
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::ID;
    use crate::{generate, Mutant, Selection};

    fn mutants(source: &str) -> Vec<Mutant> {
        generate(
            Path::new("arithmetic.au"),
            source,
            &Selection {
                operators: vec![ID.to_owned()],
                ..Selection::default()
            },
        )
        .unwrap()
    }

    #[test]
    fn swaps_only_the_operator_token() {
        for (operator, replacement) in [("+", "-"), ("-", "+"), ("*", "//"), ("//", "*")] {
            let source = format!(
                "def calculate(x: int64, y: int64) -> int64:\n    ensures result >= 0\n    return (x {operator} -y)  # comment\n"
            );
            let mutants = mutants(&source);
            assert_eq!(mutants.len(), 1);
            let mutant = &mutants[0];
            assert_eq!(mutant.original, operator);
            assert_eq!(mutant.replacement, replacement);
            assert_eq!((mutant.line, mutant.column), (3, 15));
            assert_eq!(
                mutant.apply(&source),
                source.replace(
                    &format!("return (x {operator} -y)"),
                    &format!("return (x {replacement} -y)")
                )
            );
        }
    }

    #[test]
    fn swaps_compound_assignment_operators() {
        let source = concat!(
            "def calculate(x: int64, y: int64) -> int64:\n",
            "    ensures result >= 0\n",
            "    mut z = x\n",
            "    z += (y - 1)\n",
            "    z -= y\n",
            "    z *= y\n",
            "    z //= y\n",
            "    return z\n",
        );
        let mutants = mutants(source);
        assert_eq!(mutants.len(), 5);
        for (operator, replacement) in [("+=", "-="), ("-=", "+="), ("*=", "//="), ("//=", "*=")] {
            let mutant = mutants
                .iter()
                .find(|mutant| mutant.original == operator)
                .unwrap();
            assert_eq!(mutant.replacement, replacement);
            assert_eq!(
                mutant.apply(source),
                source.replace(&format!("z {operator}"), &format!("z {replacement}"))
            );
        }
    }

    #[test]
    fn swaps_min_max_calls_and_preserves_contracts_and_crlf() {
        let source = concat!(
            "@decorate(1 + 2)\r\n",
            "def calculate(x: int64, y: int64) -> int64:\r\n",
            "    requires x + y >= 0\r\n",
            "    ensures result == min(x, y)\r\n",
            "    assert x * y >= 0\r\n",
            "    while false:\r\n",
            "        invariant x - y >= 0\r\n",
            "        break\r\n",
            "    return max(x.min(y), y)  # résumé\r\n",
        );
        let mutants = mutants(source);
        assert_eq!(mutants.len(), 2);
        assert!(mutants.iter().all(|mutant| mutant.line == 9));
        for (operator, replacement, output) in [
            ("max", "min", "return min(x.min(y), y)"),
            ("min", "max", "return max(x.max(y), y)"),
        ] {
            let mutant = mutants
                .iter()
                .find(|mutant| mutant.original == operator)
                .unwrap();
            assert_eq!(mutant.replacement, replacement);
            assert_eq!(
                mutant.apply(source),
                source.replace("return max(x.min(y), y)", output)
            );
        }
    }
}

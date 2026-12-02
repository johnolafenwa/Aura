use aura_compiler::ast::{Expr, ExprKind, UnaryOp};

use super::{Edits, Site};

pub(crate) const ID: &str = "off-by-one";

pub(crate) fn visit(site: &Site<'_>, edits: &mut Edits<'_>) {
    match site {
        Site::Index(index) => shift_bound(index, edits),
        Site::Expr(expr) => match &expr.kind {
            ExprKind::Int(value) => shift_literal(expr, *value, edits),
            ExprKind::Call { callee, args } if matches!(&callee.kind, ExprKind::Name(name) if name == "range") => {
                for (position, argument) in args.iter().enumerate() {
                    let is_bound = match argument.name.as_deref() {
                        Some(name) => matches!(name, "start" | "stop"),
                        None => position < 2,
                    };
                    if is_bound {
                        shift_bound(&argument.value, edits);
                    }
                }
            }
            _ => {}
        },
        _ => {}
    }
}

fn shift_literal(expr: &Expr, value: u128, edits: &mut Edits<'_>) {
    let Some(range) = edits.expression(expr) else {
        return;
    };
    if let Some(increased) = value.checked_add(1) {
        edits.replace(range.clone(), increased.to_string());
    }
    let decreased = match value.checked_sub(1) {
        Some(value) => value.to_string(),
        // A sign added to the literal must bind before a following power.
        None => "(-1)".to_owned(),
    };
    edits.replace(range, decreased);
}

fn shift_bound(expr: &Expr, edits: &mut Edits<'_>) {
    if contains_only_integer_literal(expr) {
        // Visiting the literal separately already shifts this bound both ways.
        return;
    }
    let Some(range) = edits.expression(expr) else {
        return;
    };
    let original = edits.text(range.clone());
    let increased = format!("({original}) + 1");
    let decreased = format!("({original}) - 1");
    edits.replace(range.clone(), increased);
    edits.replace(range, decreased);
}

fn contains_only_integer_literal(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Int(_) => true,
        ExprKind::Unary {
            op: UnaryOp::Neg,
            expr,
        }
        | ExprKind::Group(expr) => contains_only_integer_literal(expr),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::ID;
    use crate::{Mutant, Selection, generate};

    fn mutants(source: &str) -> Vec<Mutant> {
        generate(
            Path::new("case.au"),
            source,
            &Selection {
                operators: vec![ID.to_owned()],
                ..Selection::default()
            },
        )
        .unwrap()
    }

    #[test]
    fn shifts_literal_values_and_preserves_precedence() {
        let source =
            "def sample() -> int64:\n    ensures result >= 901\n    return 1_000 + 0 ** 2\n";
        let edits = mutants(source);
        assert!(
            edits
                .iter()
                .any(|edit| edit.original == "1_000" && edit.replacement == "999")
        );
        assert!(
            edits
                .iter()
                .any(|edit| edit.original == "1_000" && edit.replacement == "1001")
        );
        assert!(
            edits.iter().any(|edit| edit.original == "0"
                && edit.apply(source).contains("return 1_000 + (-1) ** 2"))
        );
        assert!(
            edits
                .iter()
                .all(|edit| edit.line == 3 && edit.operator == ID)
        );
    }

    #[test]
    fn shifts_both_range_bounds_and_leaves_named_step_alone() {
        let source = concat!(
            "def sample(lo: int64, hi: int64, stride: int64):\n",
            "    requires lo < 901\n",
            "    for i in range(lo, stop=hi - lo, step=stride):\n",
            "        invariant 902 > 0\n",
            "        assert i < 903\n",
        );
        let edits = mutants(source);
        assert_eq!(edits.len(), 4);
        assert_eq!(edits.iter().filter(|edit| edit.original == "lo").count(), 2);
        assert!(edits.iter().any(|edit| {
            edit.apply(source)
                .contains("stop=(hi - lo) - 1, step=stride")
        }));
        assert!(edits.iter().all(|edit| edit.line == 3));
    }

    #[test]
    fn shifts_index_reads_and_writes_without_touching_crlf_or_asserts() {
        let source = concat!(
            "def sample(xs: mut list[int64], i: int64) -> int64:\r\n",
            "    ensures result == xs[901]\r\n",
            "    assert xs[902] >= 0\r\n",
            "    xs[i] = -3\r\n",
            "    return xs[i]\r\n",
        );
        let edits = mutants(source);
        assert_eq!(edits.len(), 6);
        for line in [4, 5] {
            assert_eq!(
                edits
                    .iter()
                    .filter(|edit| edit.original == "i" && edit.line == line)
                    .count(),
                2
            );
        }
        let edit = edits
            .iter()
            .find(|edit| edit.original == "i" && edit.line == 4 && edit.replacement.contains("+ 1"))
            .unwrap();
        assert_eq!(
            edit.apply(source),
            source.replace("xs[i] = -3", "xs[(i) + 1] = -3")
        );
        assert!(
            edits
                .iter()
                .any(|edit| edit.apply(source).contains("xs[i] = -4"))
        );
    }
}

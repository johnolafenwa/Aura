use aura_compiler::ast::{
    Argument, BinaryOp, CompareOp, Expr, ExprKind, Param, TypeRef, TypeRefKind,
};

use super::{Edits, Site};

pub(crate) const ID: &str = "swap-operands";

pub(crate) fn visit(site: &Site<'_>, edits: &mut Edits<'_>) {
    let Site::Expr(expr) = site else {
        return;
    };
    match &expr.kind {
        ExprKind::Binary { op, left, right }
            if is_order_sensitive(*op)
                || *op == BinaryOp::Add
                    && (is_sequence_literal(left) || is_sequence_literal(right)) =>
        {
            swap(left, right, true, edits);
        }
        ExprKind::Membership {
            value, container, ..
        } => swap(value, container, true, edits),
        ExprKind::CompareChain { first, links } => {
            let mut left = first.as_ref();
            for link in links {
                if link.op.as_binary_op().is_some_and(is_order_sensitive)
                    || matches!(link.op, CompareOp::In | CompareOp::NotIn)
                {
                    swap(left, &link.operand, true, edits);
                }
                left = &link.operand;
            }
        }
        ExprKind::Call { callee, args } => swap_arguments(callee, args, edits),
        _ => {}
    }
}

fn is_order_sensitive(op: BinaryOp) -> bool {
    matches!(
        op,
        BinaryOp::Sub
            | BinaryOp::Div
            | BinaryOp::FloorDiv
            | BinaryOp::Mod
            | BinaryOp::Pow
            | BinaryOp::Shl
            | BinaryOp::Shr
            | BinaryOp::Less
            | BinaryOp::LessEq
            | BinaryOp::Greater
            | BinaryOp::GreaterEq
    )
}

fn is_sequence_literal(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Group(inner) => is_sequence_literal(inner),
        ExprKind::String(_) | ExprKind::FString(_) | ExprKind::List(_) => true,
        _ => false,
    }
}

fn argument_pairs(callee: &Expr, args: &[Argument], edits: &Edits<'_>) -> Vec<(usize, usize)> {
    let Some(params) = edits.callee_parameters(callee) else {
        return Vec::new();
    };
    let mut positional = params.iter().filter(|param| !param.keyword_only);
    let slots: Vec<_> = args
        .iter()
        .map(|argument| match &argument.name {
            Some(name) => params.iter().find(|param| param.name == *name),
            None => positional.next(),
        })
        .collect();
    let mut result = Vec::new();
    for (left_index, left) in slots.iter().enumerate() {
        let Some(left) = left else {
            continue;
        };
        for (right_index, right) in slots.iter().enumerate().skip(left_index + 1) {
            if right.is_some_and(|right| compatible_parameters(left, right)) {
                result.push((left_index, right_index));
            }
        }
    }
    result
}

fn swap_arguments(callee: &Expr, args: &[Argument], edits: &mut Edits<'_>) {
    for (left, right) in argument_pairs(callee, args, edits) {
        swap(&args[left].value, &args[right].value, false, edits);
    }
}

fn compatible_parameters(left: &Param, right: &Param) -> bool {
    left.mode == right.mode && same_type(&left.ty, &right.ty)
}

fn same_type(left: &TypeRef, right: &TypeRef) -> bool {
    if left.indirect != right.indirect {
        return false;
    }
    match (&left.kind, &right.kind) {
        (
            TypeRefKind::Named { name, args },
            TypeRefKind::Named {
                name: other_name,
                args: other_args,
            },
        ) => name == other_name && same_types(args, other_args),
        (TypeRefKind::Union(items), TypeRefKind::Union(other_items))
        | (TypeRefKind::Tuple(items), TypeRefKind::Tuple(other_items)) => {
            same_types(items, other_items)
        }
        // Callable comparison needs the resolved signature and its defaults.
        _ => false,
    }
}

fn same_types(left: &[TypeRef], right: &[TypeRef]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(left, right)| same_type(left, right))
}

fn swap(left: &Expr, right: &Expr, protect_precedence: bool, edits: &mut Edits<'_>) {
    let (Some(first), Some(second)) = (edits.expression(left), edits.expression(right)) else {
        return;
    };
    if first.end > second.start {
        return;
    }
    let first_text = edits.text(first.clone());
    let second_text = edits.text(second.clone());
    if first_text == second_text {
        return;
    }
    let between = edits.text(first.end..second.start);
    let replacement = format!(
        "{}{}{}",
        operand_text(second_text, right, protect_precedence),
        between,
        operand_text(first_text, left, protect_precedence)
    );
    edits.replace(first.start..second.end, replacement);
}

/// Preserve binding when an expression moves between operand positions.
fn operand_text<'a>(
    text: &'a str,
    expr: &Expr,
    protect_precedence: bool,
) -> std::borrow::Cow<'a, str> {
    if protect_precedence
        && matches!(
            expr.kind,
            ExprKind::Unary { .. }
                | ExprKind::Binary { .. }
                | ExprKind::Conditional { .. }
                | ExprKind::CompareChain { .. }
                | ExprKind::Membership { .. }
                | ExprKind::IsNone { .. }
                | ExprKind::Lambda { .. }
                | ExprKind::Match { .. }
                | ExprKind::Cast { .. }
                | ExprKind::Try(_)
        )
    {
        format!("({text})").into()
    } else {
        text.into()
    }
}

#[cfg(test)]
mod tests {
    use crate::{generate, Selection};
    use std::path::Path;

    fn swapped(source: &str) -> Vec<String> {
        generate(
            Path::new("swap.au"),
            source,
            &Selection {
                operators: vec!["swap-operands".to_owned()],
                ..Selection::default()
            },
        )
        .unwrap()
        .iter()
        .map(|mutant| mutant.apply(source))
        .collect()
    }

    #[test]
    fn swaps_left_associative_operands_without_regrouping_the_expression() {
        let source = concat!(
            "def difference(x: int64, y: int64, z: int64) -> int64:\n",
            "    ensures result == x - y - z\n",
            "    return x - y - z\n",
        );
        let mutants = swapped(source);
        assert_eq!(mutants.len(), 2);
        for replacement in ["return y - x - z", "return z - (x - y)"] {
            assert!(mutants.contains(&source.replace("return x - y - z", replacement)));
        }
    }

    #[test]
    fn swaps_values_in_positional_and_keyword_slots_with_the_same_type() {
        let source = concat!(
            "def helper(x: int64, show: bool, y: int64) -> int64:\r\n",
            "    return x - y\r\n",
            "\r\n",
            "def example() -> int64:\r\n",
            "    ensures result == helper(10, false, 2)\r\n",
            "    assert helper(10, false, 2) >= 0\r\n",
            "    return helper(10, show=false, y=2)  # café\r\n",
        );
        assert_eq!(
            swapped(source),
            [source.replace(
                "return helper(10, show=false, y=2)",
                "return helper(2, show=false, y=10)",
            )]
        );
    }

    #[test]
    fn recognizes_nested_formal_types_across_distinct_spans() {
        let source = concat!(
            "def helper(x: list[int64], y: list[int64], z: list[bool]) -> int64:\n",
            "    return len(x)\n",
            "def example() -> int64:\n",
            "    ensures result >= 0\n",
            "    return helper([0], [1], [false])\n",
        );
        assert_eq!(
            swapped(source),
            [source.replace("helper([0], [1], [false])", "helper([1], [0], [false])")]
        );
    }
}

//! `old(items)` in an `ensures` that reads only its length keeps the length
//! on entry in place of a copy of the whole container.

use std::borrow::Cow;

use super::*;
use crate::ast::{ContractClause, ExprKind};

/// The receiver of `len(value)` or `value.len()`.
fn measured(expr: &Expr, free_len: bool) -> Option<&Expr> {
    let ExprKind::Call { callee, args } = &expr.kind else {
        return None;
    };
    match (&callee.kind, args.as_slice()) {
        (ExprKind::Name(name), [argument])
            if free_len && name == "len" && argument.name.is_none() =>
        {
            Some(&argument.value)
        }
        (ExprKind::Member { object, field }, []) if field == "len" => Some(object),
        _ => None,
    }
}

fn is_name(expr: &Expr, name: &str) -> bool {
    match &expr.kind {
        ExprKind::Name(found) => found == name,
        ExprKind::Group(inner) => is_name(inner, name),
        _ => false,
    }
}

/// Replaces each length of `name` in `expr` with `name` itself. False when
/// `expr` reads anything else of it.
fn read_length(expr: &mut Expr, name: &str, free_len: bool) -> bool {
    if measured(expr, free_len).is_some_and(|value| is_name(value, name)) {
        expr.kind = ExprKind::Name(name.to_string());
        return true;
    }
    if is_name(expr, name) {
        return false;
    }
    let mut only_length = true;
    expr.for_each_child_mut(&mut |child| only_length &= read_length(child, name, free_len));
    only_length
}

impl Lowerer<'_> {
    /// `contracts` with each `old` value that is read only for its length
    /// turned into that length.
    pub(super) fn keep_old_lengths<'c>(
        &mut self,
        contracts: &'c [ContractClause],
    ) -> Cow<'c, [ContractClause]> {
        if contracts.iter().all(|clause| clause.olds.is_empty()) {
            return Cow::Borrowed(contracts);
        }
        // An import or a class may give the name to something else.
        let free_len =
            !self.program.functions.contains_key("len") && self.resolve_class_info("len").is_none();
        let mut contracts = contracts.to_vec();
        for clause in &mut contracts {
            for old in &mut clause.olds {
                let sized = matches!(
                    self.infer_expr_type(&old.expr),
                    Some(Type::Named(name, _))
                        if matches!(name.as_str(), "list" | "dict" | "set" | "str")
                );
                let mut condition = clause.condition.clone();
                if !sized || !read_length(&mut condition, &old.name, free_len) {
                    continue;
                }
                clause.condition = condition;
                let span = old.expr.span;
                old.expr = Expr {
                    kind: ExprKind::Call {
                        callee: Box::new(Expr {
                            kind: ExprKind::Member {
                                object: Box::new(old.expr.clone()),
                                field: "len".to_string(),
                            },
                            span,
                        }),
                        args: Vec::new(),
                    },
                    span,
                };
            }
        }
        Cow::Owned(contracts)
    }
}

#[cfg(test)]
#[path = "mir_old_lengths_tests.rs"]
mod tests;

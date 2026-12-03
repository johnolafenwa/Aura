//! Tensor shape types: `Tensor[float32, (B, T, C)]` on a parameter or the
//! result of a function (ADR-0230). A shape is a contract about the
//! tensor's `shape()`, and the parser turns it into one, the way it turns
//! a refinement into one: a parameter's shape becomes a `requires`, the
//! result's an `ensures`. The type itself stays `Tensor[float32]`.
//!
//! Each axis is a size, a name, or `_`. A size must match exactly. A name
//! that is a parameter of the function must equal that parameter. Any
//! other name stands for the size of the axis where it first appears, and
//! every later axis with that name must have the same size. `_` matches
//! any size. Every shape also fixes the tensor's number of axes.

use std::collections::BTreeMap;

use super::{parse_expression, Parser};
use crate::ast::{ContractClause, ContractKind, Expr, TypeRef, TypeRefKind};
use crate::diag::{Diagnostic, Result, Span};
use crate::lexer::TokenKind;

/// The axis that matches any size.
const ANY_AXIS: &str = "_";

/// One axis of a shape type.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Axis {
    Size(String),
    Name(String),
    Any,
}

/// A shape written on a parameter or the result, about `value`.
#[derive(Clone, Debug)]
pub(super) struct TensorShape {
    value: String,
    kind: ContractKind,
    axes: Vec<Axis>,
    span: Span,
}

impl TensorShape {
    pub(super) fn span(&self) -> Span {
        self.span
    }
}

/// Whether `name` names the tensor type.
fn is_tensor(name: &str) -> bool {
    name.rsplit('.').next() == Some("Tensor")
}

/// The axes a shape argument holds, when `ty` is one.
fn shape_axes(ty: &TypeRef) -> Option<Vec<Axis>> {
    let TypeRefKind::Tuple(elements) = &ty.kind else {
        return None;
    };
    elements
        .iter()
        .map(|element| match &element.kind {
            TypeRefKind::Named { name, args } if args.is_empty() => Some(if name == ANY_AXIS {
                Axis::Any
            } else if name.chars().all(|ch| ch.is_ascii_digit()) {
                Axis::Size(name.clone())
            } else {
                Axis::Name(name.clone())
            }),
            _ => None,
        })
        .collect()
}

/// Whether `ty` is a tensor type with a shape.
pub(super) fn has_shape(ty: &TypeRef) -> bool {
    matches!(&ty.kind, TypeRefKind::Named { name, args } if is_tensor(name) && args.len() == 2)
}

fn bad_axis(span: Span) -> Diagnostic {
    Diagnostic::coded_at(
        "AU2162",
        span,
        "an axis of a tensor shape type must be a size, a name, or `_`",
    )
    .with_help("write a shape such as `(B, T, 768)` or `(N, _)`")
}

pub(super) fn misplaced_shape(span: Span) -> Diagnostic {
    Diagnostic::coded_at(
        "AU2161",
        span,
        "a tensor shape type is allowed only as the whole type of a parameter or a result",
    )
    .with_help(
        "write `Tensor[E, (A, B)]` on a parameter or the result of a function or method, or state the shape with a contract about `shape()`",
    )
}

impl Parser {
    /// Reads the shape argument of `Tensor[E, (A, B)]`, after `E`, as a
    /// tuple of the axes' names. `allowed` says whether the tensor is the
    /// whole type of a parameter or a result.
    pub(super) fn parse_tensor_shape(&mut self, allowed: bool) -> Result<TypeRef> {
        let span = self.expect_simple(TokenKind::LParen)?.span;
        if !allowed {
            return Err(misplaced_shape(span));
        }
        let mut axes = Vec::new();
        loop {
            let axis_span = self.current_span();
            let axis = match self.current_kind().clone() {
                TokenKind::IntLiteral(size) => Some(size.to_string()),
                TokenKind::Identifier(name) => Some(name),
                _ => None,
            };
            let ends = matches!(
                self.peek_kind(1),
                Some(TokenKind::Comma | TokenKind::RParen)
            );
            let Some(axis) = axis.filter(|_| ends) else {
                return Err(bad_axis(axis_span));
            };
            self.bump();
            axes.push(TypeRef::named(axis, Vec::new(), false, axis_span));
            if !self.eat_list_comma(&TokenKind::RParen) {
                break;
            }
            if self.at_simple(&TokenKind::RParen) {
                break;
            }
        }
        self.expect_simple(TokenKind::RParen)?;
        Ok(TypeRef::tuple(axes, false, span))
    }

    /// Takes the shape off the tensor type `ty` of `value` (a parameter's
    /// name, or `result`) and keeps it for the signature's contract.
    pub(super) fn take_tensor_shape(&mut self, value: &str, kind: ContractKind, ty: &mut TypeRef) {
        let TypeRefKind::Named { name, args } = &mut ty.kind else {
            return;
        };
        if !is_tensor(name) || args.len() != 2 {
            return;
        }
        let Some(axes) = shape_axes(&args[1]) else {
            return;
        };
        let span = args[1].span;
        args.truncate(1);
        self.shapes.push(TensorShape {
            value: value.to_string(),
            kind,
            axes,
            span,
        });
    }

    /// The clauses the shapes read on the signature give, with
    /// `params` the names of the signature's parameters.
    pub(super) fn shape_clauses(&mut self) -> Vec<ContractClause> {
        let shapes = std::mem::take(&mut self.shapes);
        let params = std::mem::take(&mut self.signature_params);
        let mut sizes: BTreeMap<String, String> = BTreeMap::new();
        let mut clauses = Vec::new();
        for shape in shapes {
            let value = &shape.value;
            let mut parts = vec![format!("len({value}.shape()) == {}", shape.axes.len())];
            for (index, axis) in shape.axes.iter().enumerate() {
                let size = format!("{value}.shape()[{index}]");
                match axis {
                    Axis::Any => {}
                    Axis::Size(literal) => parts.push(format!("{size} == {literal}")),
                    Axis::Name(name) if params.contains(name) => {
                        parts.push(format!("{size} == {name}"));
                    }
                    Axis::Name(name) => match sizes.get(name) {
                        Some(first) => parts.push(format!("{size} == {first}")),
                        None => {
                            sizes.insert(name.clone(), size);
                        }
                    },
                }
            }
            let text = parts.join(" and ");
            let mut condition =
                parse_expression(&text).expect("a generated shape condition parses");
            set_spans(&mut condition, shape.span);
            clauses.push(ContractClause {
                kind: shape.kind,
                condition,
                span: shape.span,
                text,
                end_line: shape.span.line,
                olds: Vec::new(),
            });
        }
        clauses
    }
}

/// Places every part of `expr` at `span`, the shape it was made from.
fn set_spans(expr: &mut Expr, span: Span) {
    expr.span = span;
    expr.for_each_child_mut(&mut |child| set_spans(child, span));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn axes(names: &[&str]) -> TypeRef {
        let span = Span::new(1, 1);
        TypeRef::tuple(
            names
                .iter()
                .map(|name| TypeRef::named(*name, Vec::new(), false, span))
                .collect(),
            false,
            span,
        )
    }

    #[test]
    fn axes_are_sizes_names_or_any() {
        assert_eq!(
            shape_axes(&axes(&["B", "3", "_"])),
            Some(vec![
                Axis::Name("B".to_string()),
                Axis::Size("3".to_string()),
                Axis::Any
            ])
        );
    }
}

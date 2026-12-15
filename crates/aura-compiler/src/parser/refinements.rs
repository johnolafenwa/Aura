//! Refinement types: `T where condition` on a parameter, a result, a type
//! alias or a class field. A refinement is a contract written on the
//! type, and the parser turns it into one (ADR-0229): a parameter's
//! becomes a `requires`, a result's an `ensures`, a field's a class
//! `invariant`. A type alias's refinement is copied, with `self` replaced
//! by the value, onto each parameter, result and field of the module
//! that has the alias as its type. So refinements go through the same
//! checks as every other contract: the verifier proves them (the built-in
//! engine first), and the program checks them at run time until then.

use std::collections::BTreeMap;

use super::{rewrite_olds, rewrite_quantifiers, Parser};
use crate::ast::{
    ContractClause, ContractKind, Expr, ExprKind, FunctionDecl, Item, Module, Param, TypeRef,
    TypeRefKind, CLASS_INVARIANT_METHOD,
};
use crate::diag::{Diagnostic, Result, Span};
use crate::lexer::TokenKind;

/// The word that starts a refinement. It is a keyword only right after
/// the type of a parameter, result, alias or field.
pub(crate) const WHERE: &str = "where";

/// A type alias's refinement: its condition about `self`, as written.
#[derive(Clone, Debug)]
pub struct Refinement {
    pub condition: Expr,
    pub text: String,
    pub span: Span,
}

impl Parser {
    /// Whether the current token starts a refinement.
    pub(super) fn at_refinement(&self) -> bool {
        matches!(self.current_kind(), TokenKind::Identifier(word) if word == WHERE)
    }

    /// Reads `where condition` when it comes next.
    pub(super) fn parse_refinement(&mut self) -> Result<Option<Refinement>> {
        if !self.at_refinement() {
            return Ok(None);
        }
        let span = self.bump().span;
        let start = self.current_span();
        let mut condition = self.parse_expr()?;
        let end = self.current_span();
        rewrite_quantifiers(&mut condition);
        self.rename_ghost_reads(&mut condition);
        Ok(Some(Refinement {
            condition,
            text: self.source_between(start, end),
            span,
        }))
    }

    /// Reads a refinement after the type of a parameter or the result, and
    /// keeps it as a clause of `kind` for the function being parsed.
    pub(super) fn parse_signature_refinement(&mut self, kind: ContractKind) -> Result<()> {
        if let Some(refinement) = self.parse_refinement()? {
            let clause = clause(kind, refinement);
            self.refinements.push(clause);
        }
        Ok(())
    }

    /// The refinements read since the last call, as clauses: the
    /// parameters' `requires` first, then the result's `ensures`.
    /// Tensor shapes on the signature come first.
    pub(super) fn take_refinements(&mut self) -> Vec<ContractClause> {
        let mut clauses = self.shape_clauses();
        clauses.append(&mut self.refinements);
        clauses
    }

    /// Rejects refinements read on a signature that has no contract, such
    /// as a local function's.
    pub(super) fn reject_refinements(&mut self, what: &str) -> Result<()> {
        if let Some(shape) = self.shapes.first() {
            return Err(super::tensor_shapes::misplaced_shape(shape.span()));
        }
        match self.take_refinements().first() {
            Some(clause) => Err(misplaced(clause.span, what)),
            None => Ok(()),
        }
    }

    /// The source text from `start` up to, not including, `end`, joined
    /// onto one line.
    pub(super) fn source_between(&self, start: Span, end: Span) -> String {
        let line = |number: usize| {
            self.source_lines
                .get(number.saturating_sub(1))
                .map_or("", String::as_str)
        };
        let column = |text: &str, column: usize| {
            text.char_indices()
                .nth(column.saturating_sub(1))
                .map_or(text.len(), |(at, _)| at)
        };
        if start.line == end.line {
            let text = line(start.line);
            let from = column(text, start.column);
            let to = column(text, end.column).max(from);
            return text[from..to].trim().to_string();
        }
        let mut parts = Vec::new();
        let first = line(start.line);
        parts.push(first[column(first, start.column)..].trim().to_string());
        for number in start.line + 1..end.line {
            parts.push(line(number).trim().to_string());
        }
        let last = line(end.line);
        parts.push(last[..column(last, end.column)].trim().to_string());
        parts.retain(|part| !part.is_empty());
        parts.join(" ")
    }
}

/// The clause a refinement becomes.
pub(super) fn clause(kind: ContractKind, refinement: Refinement) -> ContractClause {
    let mut condition = refinement.condition;
    let mut olds = Vec::new();
    if kind == ContractKind::Ensures {
        rewrite_olds(&mut condition, &mut olds);
    }
    ContractClause {
        kind,
        condition,
        span: refinement.span,
        text: refinement.text,
        end_line: refinement.span.line,
        olds,
    }
}

/// A field's refinement, about `self` (the field's value), as a class
/// invariant about `self.field`.
pub(super) fn field_refinement(refinement: Refinement, field: &str, span: Span) -> Refinement {
    let value = Expr {
        kind: ExprKind::Member {
            object: Box::new(name_expr("self", span)),
            field: field.to_string(),
        },
        span,
    };
    Refinement {
        condition: replace_self(&refinement.condition, &value),
        text: replace_self_text(&refinement.text, &format!("self.{field}")),
        span: refinement.span,
    }
}

fn misplaced(span: Span, what: &str) -> Diagnostic {
    Diagnostic::coded_at(
        "AU2160",
        span,
        format!("{what} cannot have a refinement"),
    )
    .with_help(
        "write `T where condition` on a parameter or the result of a function, method or `extern` function, on a type alias, or on a class field",
    )
}

/// `expr` with each `self` replaced by `value`.
fn replace_self(expr: &Expr, value: &Expr) -> Expr {
    fn visit(expr: &mut Expr, value: &Expr) {
        if matches!(&expr.kind, ExprKind::Name(name) if name == "self") {
            *expr = value.clone();
            return;
        }
        expr.for_each_child_mut(&mut |child| visit(child, value));
    }
    let mut copy = expr.clone();
    visit(&mut copy, value);
    copy
}

/// `text` with each word `self` replaced by `value`.
fn replace_self_text(text: &str, value: &str) -> String {
    let mut out = String::new();
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        if word == "self" {
            out.push_str(value);
        } else {
            out.push_str(word);
        }
        word.clear();
    };
    for ch in text.chars() {
        if ch.is_alphanumeric() || ch == '_' {
            word.push(ch);
        } else {
            flush(&mut word, &mut out);
            out.push(ch);
        }
    }
    flush(&mut word, &mut out);
    out
}

/// The refinement of alias `ty` names, when it names one of `aliases`
/// with no type arguments.
fn alias_refinement<'a>(
    ty: &TypeRef,
    aliases: &'a BTreeMap<String, Refinement>,
) -> Option<&'a Refinement> {
    match &ty.kind {
        TypeRefKind::Named { name, args } if args.is_empty() => aliases.get(name),
        _ => None,
    }
}

fn name_expr(name: &str, span: Span) -> Expr {
    Expr {
        kind: ExprKind::Name(name.to_string()),
        span,
    }
}

/// The clause alias refinement `refinement` gives the value `value`
/// (written `text`), as a clause of `kind` at `span`.
fn instance(
    refinement: &Refinement,
    kind: ContractKind,
    value: &Expr,
    text: &str,
    span: Span,
) -> ContractClause {
    let mut condition = replace_self(&refinement.condition, value);
    // The clause reports where the value is declared, and says the alias
    // it came from.
    condition.span = span;
    clause(
        kind,
        Refinement {
            condition,
            text: replace_self_text(&refinement.text, text),
            span,
        },
    )
}

/// The clauses the alias types of `params` and `return_type` refine
/// them with: a `requires` for each parameter, then an `ensures`.
fn signature_clauses(
    params: &[Param],
    return_type: &TypeRef,
    aliases: &BTreeMap<String, Refinement>,
) -> (Vec<ContractClause>, Option<ContractClause>) {
    let mut requires = Vec::new();
    for param in params {
        if let Some(refinement) = alias_refinement(&param.ty, aliases) {
            let value = name_expr(&param.name, param.span);
            requires.push(instance(
                refinement,
                ContractKind::Requires,
                &value,
                &param.name,
                param.span,
            ));
        }
    }
    let ensures = alias_refinement(return_type, aliases).map(|refinement| {
        let span = return_type.span;
        instance(
            refinement,
            ContractKind::Ensures,
            &name_expr("result", span),
            "result",
            span,
        )
    });
    (requires, ensures)
}

/// `contracts` with `requires` before them and `ensures` after.
fn surround(
    contracts: &mut Vec<ContractClause>,
    (mut requires, ensures): (Vec<ContractClause>, Option<ContractClause>),
) {
    if requires.is_empty() && ensures.is_none() {
        return;
    }
    requires.append(contracts);
    requires.extend(ensures);
    *contracts = requires;
}

/// Adds to `function` the clauses its parameters' and result's alias
/// types refine them with.
fn refine_function(function: &mut FunctionDecl, aliases: &BTreeMap<String, Refinement>) {
    let clauses = signature_clauses(&function.params, &function.return_type, aliases);
    surround(&mut function.contracts, clauses);
}

/// Applies the refinements of the module's type aliases to the
/// parameters, results and class fields that have them as their type.
pub(crate) fn apply_alias_refinements(module: &mut Module) {
    let aliases: BTreeMap<String, Refinement> = module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::TypeAlias(alias) => alias
                .refinement
                .clone()
                .map(|refinement| (alias.name.clone(), refinement)),
            _ => None,
        })
        .collect();
    if aliases.is_empty() {
        return;
    }
    for item in &mut module.items {
        match item {
            Item::Function(function) => refine_function(function, &aliases),
            Item::ExternFunction(function) => {
                let clauses = signature_clauses(&function.params, &function.return_type, &aliases);
                surround(&mut function.contracts, clauses);
            }
            Item::Class(class) => {
                for method in &mut class.methods {
                    if method.name != CLASS_INVARIANT_METHOD {
                        refine_function(method, &aliases);
                    }
                }
                let invariants: Vec<ContractClause> = class
                    .fields
                    .iter()
                    .filter_map(|field| {
                        let refinement = alias_refinement(&field.ty, &aliases)?;
                        let value = Expr {
                            kind: ExprKind::Member {
                                object: Box::new(name_expr("self", field.span)),
                                field: field.name.clone(),
                            },
                            span: field.span,
                        };
                        Some(instance(
                            refinement,
                            ContractKind::Invariant,
                            &value,
                            &format!("self.{}", field.name),
                            field.span,
                        ))
                    })
                    .collect();
                if invariants.is_empty() {
                    continue;
                }
                match class
                    .methods
                    .iter_mut()
                    .find(|method| method.name == CLASS_INVARIANT_METHOD)
                {
                    Some(method) => method.contracts.extend(invariants),
                    None => {
                        let span = invariants[0].span;
                        class.methods.push(super::class_invariant_method(
                            class.public,
                            span,
                            invariants,
                        ));
                    }
                }
            }
            Item::Trait(trait_decl) => {
                for method in &mut trait_decl.methods {
                    refine_function(method, &aliases);
                }
            }
            // A trait implementation's methods take the trait's contract,
            // and cannot have clauses of their own.
            Item::Impl(_) | Item::TypeAlias(_) | Item::Enum(_) | Item::ExternOpaqueClass(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_is_replaced_as_a_whole_word() {
        assert_eq!(
            replace_self_text("0 <= self and self < len(self_items)", "x"),
            "0 <= x and x < len(self_items)"
        );
        assert_eq!(replace_self_text("self", "result"), "result");
    }
}

//! Proof steps (ADR-0241, ADR-0242): `assert ... by` hints, `calc`
//! chains and `reveal`.
//!
//! None of them runs. A `by` block holds statements only the verifier
//! reads, whose facts serve the one check before it. A `calc` chain is
//! read as checks only the verifier performs: one per step, each with its
//! own hints, inside the `by` block of a check of the whole chain, so only
//! the chain's conclusion is known after it. A `reveal` is a check of
//! `True` that shows the bodies of `opaque spec def` functions to the
//! proofs after it.

use super::{rewrite_quantifiers, Parser};
use crate::ast::{AssertStmt, CompareOp, Expr, ExprKind, ExprStmt, Stmt};
use crate::diag::{Diagnostic, Result, Span};
use crate::lexer::TokenKind;

/// A proof step written wrong: the code of every misused contract form.
const MISUSED: &str = "AU2048";

/// One step of a `calc` chain: its relation and where it is, the term, the
/// hints, and the term's source text.
type CalcStep = (CompareOp, Span, Expr, Option<Vec<Stmt>>, String);

/// The word that starts a `calc` chain, a keyword only before `:` and the
/// end of the line.
const CALC: &str = "calc";
/// The word before the hints of a check.
const BY: &str = "by";
/// The word that shows an `opaque spec def`'s body, a keyword only at the
/// start of a statement before a name.
const REVEAL: &str = "reveal";

impl Parser {
    /// `calc:` at the end of a line starts a chain.
    pub(super) fn at_calc_stmt(&self) -> bool {
        matches!(self.current_kind(), TokenKind::Identifier(name) if name == CALC)
            && matches!(self.peek_kind(1), Some(TokenKind::Colon))
            && matches!(self.peek_kind(2), Some(TokenKind::Newline))
    }

    /// `reveal name[, name...]`: a name follows the word, which no other
    /// statement allows.
    pub(super) fn at_reveal_stmt(&self) -> bool {
        matches!(self.current_kind(), TokenKind::Identifier(name) if name == REVEAL)
            && matches!(self.peek_kind(1), Some(TokenKind::Identifier(_)))
            && matches!(
                self.peek_kind(2),
                Some(TokenKind::Newline | TokenKind::Comma | TokenKind::Dot | TokenKind::Dedent)
                    | Some(TokenKind::Eof)
                    | None
            )
    }

    /// `opaque spec def` at module level.
    pub(super) fn at_opaque_spec_def_start(&self) -> bool {
        matches!(self.current_kind(), TokenKind::KwOpaque)
            && matches!(self.peek_kind(1), Some(TokenKind::Identifier(name)) if name == "spec")
            && matches!(self.peek_kind(2), Some(TokenKind::KwDef))
    }

    /// Whether `by` comes next, after a check's condition or a `calc`
    /// step.
    fn at_by(&self) -> bool {
        matches!(self.current_kind(), TokenKind::Identifier(name) if name == BY)
    }

    /// Reads `by:` and its indented block, or `by` and one lemma call on
    /// the same line, when `by` comes next. The caller ends the statement:
    /// after a block there is nothing left to end.
    pub(super) fn parse_by_hints(&mut self) -> Result<Option<Vec<Stmt>>> {
        if !self.at_by() {
            return Ok(None);
        }
        let span = self.bump().span;
        if self.eat_simple(&TokenKind::Colon).is_some() {
            self.expect_simple(TokenKind::Newline)?;
            let body = self.parse_block()?;
            if body.is_empty() {
                return Err(Diagnostic::coded_at(
                    MISUSED,
                    span,
                    "a `by` block needs at least one hint",
                ));
            }
            return Ok(Some(body));
        }
        if self.at_simple(&TokenKind::Newline) || self.at_eof() {
            return Err(Diagnostic::coded_at(
                MISUSED,
                span,
                "write the hint after `by`: a lemma call on the same line, or `by:` and an indented block",
            ));
        }
        let start = self.current_span();
        let mut expr = self.parse_non_tuple_expr()?;
        self.rename_ghost_reads(&mut expr);
        Ok(Some(vec![Stmt::Expr(ExprStmt {
            expr,
            span: start,
            discarded: false,
        })]))
    }

    /// A `calc` chain: the first term on its own line, then one step per
    /// line, each a comparison operator, a term and optional hints.
    pub(super) fn parse_calc_stmt(&mut self) -> Result<Stmt> {
        let span = self.bump().span;
        self.expect_simple(TokenKind::Colon)?;
        self.expect_simple(TokenKind::Newline)?;
        self.expect_simple(TokenKind::Indent)?;
        while self.eat_simple(&TokenKind::Newline).is_some() {}
        let first_start = self.current_span();
        let first = self.parse_calc_term()?;
        let mut previous_text = self.source_between(first_start, self.current_span());
        if self.at_by() {
            return Err(Diagnostic::coded_at(
                MISUSED,
                self.current_span(),
                "the first line of a `calc` chain is a term; hints go after a step",
            ));
        }
        self.expect_statement_terminator()?;
        let mut steps: Vec<CalcStep> = Vec::new();
        while !self.at_simple(&TokenKind::Dedent) && !self.at_eof() {
            if self.eat_simple(&TokenKind::Newline).is_some() {
                continue;
            }
            let op_span = self.current_span();
            let op = match self.current_kind() {
                TokenKind::EqEq => CompareOp::Eq,
                TokenKind::NotEq => CompareOp::NotEq,
                TokenKind::Less => CompareOp::Less,
                TokenKind::LessEq => CompareOp::LessEq,
                TokenKind::Greater => CompareOp::Greater,
                TokenKind::GreaterEq => CompareOp::GreaterEq,
                _ => return Err(Diagnostic::coded_at(
                    MISUSED,
                    op_span,
                    "each step of a `calc` chain starts with `==`, `!=`, `<`, `<=`, `>` or `>=`",
                )),
            };
            self.bump();
            let term_start = self.current_span();
            let term = self.parse_calc_term()?;
            let term_end = self.current_span();
            let text = self.source_between(term_start, term_end);
            let hints = self.parse_by_hints()?;
            self.expect_statement_terminator()?;
            steps.push((op, op_span, term, hints, text));
        }
        self.expect_simple(TokenKind::Dedent)?;
        if steps.is_empty() {
            return Err(Diagnostic::coded_at(
                MISUSED,
                span,
                "a `calc` chain needs at least one step after its first term",
            ));
        }
        let relation = chain_relation(&steps)?;
        let last = steps.last().expect("one step at least").2.clone();
        let mut checks = Vec::with_capacity(steps.len());
        let mut previous = first.clone();
        for (number, (op, op_span, term, hints, text)) in steps.into_iter().enumerate() {
            let condition = compare(op, previous, term.clone(), op_span);
            checks.push(Stmt::Assert(proof_check(
                condition,
                Some(format!(
                    "calc step {}: {previous_text} {} {text}",
                    number + 1,
                    symbol(op)
                )),
                op_span,
                hints,
            )));
            previous = term;
            previous_text = text;
        }
        let conclusion = compare(relation, first, last, span);
        Ok(Stmt::Assert(proof_check(
            conclusion,
            Some(format!(
                "calc chain: the first term {} the last",
                symbol(relation)
            )),
            span,
            Some(checks),
        )))
    }

    /// One term of a `calc` chain: an expression with no comparison at
    /// its top, which the next step's operator would start.
    fn parse_calc_term(&mut self) -> Result<Expr> {
        let mut term = self.parse_non_tuple_expr()?;
        rewrite_quantifiers(&mut term);
        self.rename_ghost_reads(&mut term);
        Ok(term)
    }

    /// `reveal name[, name...]`.
    pub(super) fn parse_reveal_stmt(&mut self) -> Result<Stmt> {
        let span = self.bump().span;
        let mut reveals = Vec::new();
        loop {
            let name_span = self.current_span();
            let mut name = self.expect_identifier()?;
            while self.eat_simple(&TokenKind::Dot).is_some() {
                name.push('.');
                name.push_str(&self.expect_identifier()?);
            }
            reveals.push((name, name_span));
            if self.eat_simple(&TokenKind::Comma).is_none() {
                break;
            }
        }
        self.expect_statement_terminator()?;
        let mut check = proof_check(
            Expr {
                kind: ExprKind::Bool(true),
                span,
            },
            None,
            span,
            None,
        );
        check.reveals = reveals;
        Ok(Stmt::Assert(check))
    }
}

/// A check only the verifier performs.
fn proof_check(
    condition: Expr,
    message: Option<String>,
    span: Span,
    by: Option<Vec<Stmt>>,
) -> AssertStmt {
    AssertStmt {
        condition,
        message: message.map(|text| Expr {
            kind: ExprKind::String(text),
            span,
        }),
        span,
        clause: None,
        todo: false,
        by,
        proof_only: true,
        reveals: Vec::new(),
    }
}

/// `left op right` as the comparison the parser builds for it.
fn compare(op: CompareOp, left: Expr, right: Expr, span: Span) -> Expr {
    let op = op
        .as_binary_op()
        .expect("a `calc` operator is a comparison, not membership");
    Expr {
        kind: ExprKind::Binary {
            op,
            left: Box::new(left),
            right: Box::new(right),
        },
        span,
    }
}

fn symbol(op: CompareOp) -> &'static str {
    match op {
        CompareOp::Eq => "==",
        CompareOp::NotEq => "!=",
        CompareOp::Less => "<",
        CompareOp::LessEq => "<=",
        CompareOp::Greater => ">",
        CompareOp::GreaterEq => ">=",
        CompareOp::In => "in",
        CompareOp::NotIn => "not in",
    }
}

/// The relation between the first and the last term that the steps give:
/// `==` steps keep it, a strict step makes it strict, and `!=` combines
/// only with `==`. Steps that go up and steps that go down give nothing.
fn chain_relation<T>(steps: &[(CompareOp, Span, Expr, T, String)]) -> Result<CompareOp> {
    let mut relation = CompareOp::Eq;
    for (op, span, ..) in steps {
        let next = match (relation, *op) {
            (current, CompareOp::Eq) => current,
            (CompareOp::Eq, step) => step,
            (CompareOp::Less | CompareOp::LessEq, CompareOp::Less)
            | (CompareOp::Less, CompareOp::LessEq) => CompareOp::Less,
            (CompareOp::LessEq, CompareOp::LessEq) => CompareOp::LessEq,
            (CompareOp::Greater | CompareOp::GreaterEq, CompareOp::Greater)
            | (CompareOp::Greater, CompareOp::GreaterEq) => CompareOp::Greater,
            (CompareOp::GreaterEq, CompareOp::GreaterEq) => CompareOp::GreaterEq,
            (current, step) => {
                let message = if current == CompareOp::NotEq || step == CompareOp::NotEq {
                    "a `calc` chain with a `!=` step may have only `==` steps besides it"
                } else {
                    "a `calc` chain goes one way: its steps cannot mix `<` or `<=` with `>` or `>=`"
                };
                return Err(
                    Diagnostic::coded_at(MISUSED, *span, message).with_help(format!(
                        "the steps so far give `{}`, and this step is `{}`",
                        symbol(current),
                        symbol(step)
                    )),
                );
            }
        };
        relation = next;
    }
    Ok(relation)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(ops: &[CompareOp]) -> Vec<(CompareOp, Span, Expr, (), String)> {
        ops.iter()
            .map(|op| {
                let span = Span::new(1, 1);
                let expr = Expr {
                    kind: ExprKind::Int(0),
                    span,
                };
                (*op, span, expr, (), String::new())
            })
            .collect()
    }

    #[test]
    fn chain_relations_compose() {
        use CompareOp::*;
        let cases = [
            (vec![Eq, Eq], Eq),
            (vec![Eq, LessEq, Eq], LessEq),
            (vec![LessEq, Less], Less),
            (vec![Less, LessEq], Less),
            (vec![Less, Less], Less),
            (vec![GreaterEq, Eq, GreaterEq], GreaterEq),
            (vec![Greater, GreaterEq], Greater),
            (vec![GreaterEq, Greater], Greater),
            (vec![Eq, NotEq, Eq], NotEq),
        ];
        for (ops, expected) in cases {
            assert_eq!(chain_relation(&steps(&ops)).ok(), Some(expected), "{ops:?}");
        }
        for ops in [
            vec![Less, Greater],
            vec![NotEq, LessEq],
            vec![LessEq, NotEq],
            vec![NotEq, NotEq],
        ] {
            let error = chain_relation(&steps(&ops)).expect_err("mixed directions");
            assert_eq!(error.code, MISUSED, "{ops:?}");
        }
        assert_eq!(symbol(In), "in");
        assert_eq!(symbol(NotIn), "not in");
    }
}

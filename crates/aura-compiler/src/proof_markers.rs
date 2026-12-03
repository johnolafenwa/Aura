//! `@verified` and `@trusted("reason")` (ADR-0221).
//!
//! The parser reads decorator lines as ordinary expressions; this pass
//! takes the two proof status markers out of a function's decorator list
//! and records them on [`FunctionDecl::proof`]. They are not calls: they
//! change nothing at run time and tell `aura verify` what the function
//! promises about its proof.

use crate::ast::{Decorator, ExprKind, FunctionDecl, ProofMarker};
use crate::diag::{Diagnostic, Result};

/// A marker that is written wrong or in the wrong place.
const MISUSED: &str = "AU2150";

/// The marker `decorator` spells, if it spells one. `None` for any other
/// decorator.
fn marker(decorator: &Decorator) -> Option<Result<ProofMarker>> {
    let span = decorator.span;
    match &decorator.expr.kind {
        ExprKind::Name(name) if name == "verified" => Some(Ok(ProofMarker::Verified { span })),
        ExprKind::Name(name) if name == "trusted" => Some(Err(Diagnostic::coded_at(
            MISUSED,
            span,
            "`@trusted` needs a reason: write `@trusted(\"why the body is not proved\")`",
        ))),
        ExprKind::Call { callee, args } => match &callee.kind {
            ExprKind::Name(name) if name == "verified" => Some(Err(Diagnostic::coded_at(
                MISUSED,
                span,
                "`@verified` takes no arguments",
            ))),
            ExprKind::Name(name) if name == "trusted" => Some(match args.as_slice() {
                [argument] if argument.name.is_none() => match &argument.value.kind {
                    ExprKind::String(reason) if !reason.trim().is_empty() => {
                        Ok(ProofMarker::Trusted {
                            reason: reason.clone(),
                            span,
                        })
                    }
                    ExprKind::String(_) => Err(Diagnostic::coded_at(
                        MISUSED,
                        span,
                        "`@trusted` needs a reason that is not empty",
                    )
                    .with_help("say why the body is not proved, so a reader can check it")),
                    _ => Err(Diagnostic::coded_at(
                        MISUSED,
                        span,
                        "the reason of `@trusted` must be a string literal",
                    )),
                },
                _ => Err(Diagnostic::coded_at(
                    MISUSED,
                    span,
                    "`@trusted` takes one string: the reason the body is not proved",
                )),
            }),
            _ => None,
        },
        _ => None,
    }
}

/// Moves the proof status marker out of `decorators` onto `function`.
/// A function may carry at most one. A `spec def` or `lemma def` takes no
/// decorator line at all, so it can carry none.
pub(crate) fn take(function: &mut FunctionDecl, decorators: &mut Vec<Decorator>) -> Result<()> {
    let mut found: Option<ProofMarker> = None;
    let mut kept = Vec::with_capacity(decorators.len());
    for decorator in std::mem::take(decorators) {
        match marker(&decorator) {
            None => kept.push(decorator),
            Some(marker) => {
                let marker = marker?;
                if let Some(first) = &found {
                    let message = if first.is_trusted() == marker.is_trusted() {
                        "a function can carry its proof status marker only once"
                    } else {
                        "a function is either `@verified` or `@trusted`, not both"
                    };
                    return Err(Diagnostic::coded_at(MISUSED, marker.span(), message));
                }
                found = Some(marker);
            }
        }
    }
    *decorators = kept;
    function.proof = found;
    Ok(())
}

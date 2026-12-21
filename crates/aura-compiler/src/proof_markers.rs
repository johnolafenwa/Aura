//! `@verified` and `@trusted("reason")` (ADR-0221), and `@allow("lint")`
//! for the spec-quality lints (ADR-0231).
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

/// An `@allow` line that names no spec-quality lint (ADR-0231).
const MISUSED_ALLOW: &str = "AU2156";

/// The spec-quality lints `@allow("name", ...)` turns off, if `decorator`
/// is an `@allow` line. `None` for any other decorator.
fn allowed_lints(decorator: &Decorator) -> Option<Result<Vec<String>>> {
    let span = decorator.span;
    let args = match &decorator.expr.kind {
        ExprKind::Name(name) if name == "allow" => {
            return Some(Err(Diagnostic::coded_at(
                MISUSED_ALLOW,
                span,
                "`@allow` names the lints it turns off: write `@allow(\"unused-requires\")`",
            )))
        }
        ExprKind::Call { callee, args } => match &callee.kind {
            ExprKind::Name(name) if name == "allow" => args,
            _ => return None,
        },
        _ => return None,
    };
    let known = crate::ast::SPEC_LINT_NAMES
        .iter()
        .copied()
        .chain(crate::lint::LINT_RULES.iter().map(|rule| rule.name))
        .collect::<Vec<_>>()
        .join("`, `");
    let mut names = Vec::new();
    for argument in args {
        let name = match (&argument.name, &argument.value.kind) {
            (None, ExprKind::String(name)) => name,
            _ => {
                return Some(Err(Diagnostic::coded_at(
                    MISUSED_ALLOW,
                    span,
                    "each argument of `@allow` is the name of a lint, as a string literal",
                )))
            }
        };
        if !crate::ast::SPEC_LINT_NAMES.contains(&name.as_str()) && !crate::lint::is_lint_name(name)
        {
            return Some(Err(Diagnostic::coded_at(
                MISUSED_ALLOW,
                argument.value.span,
                format!("`@allow` does not know the lint `{name}`"),
            )
            .with_help(format!("the lints are `{known}`"))));
        }
        names.push(name.clone());
    }
    if names.is_empty() {
        return Some(Err(Diagnostic::coded_at(
            MISUSED_ALLOW,
            span,
            "`@allow` needs at least one lint name",
        )
        .with_help(format!("the lints are `{known}`"))));
    }
    Some(Ok(names))
}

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
        if let Some(names) = allowed_lints(&decorator) {
            function.allowed_lints.extend(names?);
            continue;
        }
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

# ADR-0243: Quantifier triggers

Status: Accepted.

## Context

The verifier emits `forall` and `exists` for quantifiers and lets Z3 pick
the patterns that instantiate them. A bad choice makes a proof slow,
unstable, or impossible, and the author had no way to choose.

## Decision

`forall(x in xs, condition, trigger=term)` and the `exists` form take a
third argument, a term or a tuple of terms. The parser keeps it on the
comprehension clause (`ComprehensionClause::triggers`). Sema checks that
each term is pure, type-checks, is a call, an index or a field read, and
that the terms together name every bound variable (`AU2048`). The verifier
evaluates each term with the bound names as SMT variables, refuses a term
whose head is a logical or arithmetic operator or that loses a bound name,
and emits the body as `(! body :pattern (t1 t2 ...))`. A tuple is one
multi-pattern.

## Consequences

A trigger changes only how the solver searches, never what the quantifier
means, so it cannot make a proof unsound. A trigger the verifier cannot
turn into a pattern makes the checks that read the quantifier not modeled,
with the reason, rather than asking without it.

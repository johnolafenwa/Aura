# ADR-0201: Typed lambdas and lambdas with statement bodies

Status: Accepted. Design: [checkpoint 60](../60-function-values-hold-closures-design-checkpoint.md), section D.

## Context

A lambda took its parameter types from an expected function type and had
one expression. A function with a statement body had to be a local `def`
bound to a name first.

## Decision

- `lambda (name: T, ...) -> R: expression` writes its parameter types with
  the grammar of a function's parameter list. `-> R` is optional for an
  expression body. The lambda needs no expected type; where one exists, the
  written types must equal it (`AU2002`). Against a contract that still
  names a type parameter the call infers, the written types bind it.
- A lambda whose `:` ends the line takes an indented statement body. Inside
  brackets the lexer opens the layout island a block `match` uses, so the
  body ends at the first line indented no deeper than the line holding
  `lambda`, or at a closing bracket at that depth.
- A statement body needs a result type from `->` or from context.
- Defaults, `view` results, type parameters and decorators stay with named
  functions.

## Consequences

- An unparenthesized lambda is unchanged.
- `aura fmt` keeps the layout of a line that holds a lambda with a
  statement body inside brackets, as it does for a block `match`.

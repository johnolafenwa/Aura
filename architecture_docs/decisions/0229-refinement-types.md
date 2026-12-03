# ADR-0229: Refinement types are contracts written on types

Status: Accepted.

## Context

In a proof-driven language the facts a function depends on belong in its
signature: "a non-empty list", "a percentage", "a result between `lo` and
`hi`". Aura could only state them as `requires` and `ensures` lines in the
body. John chose the syntax `T where condition` (decision 3 of the
proof-driven plan, 2026-12-02), with the value named by the parameter, by
`result`, or by `self` in type aliases and fields. Checkpoint 70 requires
one pipeline: refinements must lower to the same obligations as
contracts, so the built-in engine (ADR-0228) and the solver settle both.

## Decision

`where` is a keyword only right after the type of a parameter, a result,
a type alias or a class field. The parser turns each refinement into a
clause:

- a parameter's into a `requires`, placed before the body's clauses, in
  parameter order, so it may read earlier parameters;
- the result's into an `ensures`, after the body's clauses;
- a field's, written about `self` (the field's value), into a class
  `invariant` about `self.field`;
- a type alias's, written about `self`, is kept on the alias
  (`TypeAliasDecl::refinement`), and after the module is parsed each
  parameter, result, and field of the module whose type is the alias gets
  the clause above with `self` replaced by the value. Trait implementation
  methods are skipped: they take the trait's contract.

The clause keeps the condition as written (with the value's name for
`self`), so a failure at run time reads like any other: `` `requires`
clause failed: `0 <= p and p <= 100` ``. A refinement on a local function's
signature or an `extern "C"` class field is `AU2160`.

Subtyping by implication needs nothing new: a value whose refinement held
on entry is a fact the verifier assumes, and passing it where the same or a
weaker refinement is required is an ordinary call-site `requires` that the
engine proves from it.

## Consequences

- No type-system change: `int64 where ...` checks as `int64`, and every
  tool that reads signatures keeps working. Hover and generated docs show
  the refinement as the clause it became.
- Not yet: refinements inside other types (`list[int64 where self >= 0]`),
  aliases used from another module, refined locals, and generic aliases.
  Each needs the clause to be placed somewhere the parser does not see
  today (a loop over elements, the importing module, a statement).
- Tensor shape types (ADR-0230) follow the same rule: shapes in signatures
  become clauses about `shape(x)`.

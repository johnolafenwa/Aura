# ADR-0221: Every function has a proof status

Status: Accepted.

## Context

Aura is a proof-driven language (checkpoint 70, ADR-0220): a function's
contract is written first and the code is checked against it. Until now
`aura verify` reported checks one at a time. A reader could not tell at a
glance which functions were proved, a body the verifier could not reason
about had no way to say so in the source, and the only way to demand a
complete proof was the `--must-verify` command-line flag.

## Decision

Every function a report covers gets one of four statuses, computed from its
checks after solving:

- **proved**: every check is proved.
- **runtime-checked**: an implicit check (overflow, division, list index,
  `dict` key) is not proved or not modeled, or the body is a `todo` stub.
- **trusted**: the function is marked `@trusted("reason")`.
- **failed**: a written check (`assert`, `requires` at a call, `ensures`,
  loop `invariant`, `decreases`, class invariant) is not proved for any
  reason, the entry contract can never hold, the solvers of a cross-check
  disagree, or a `@verified` function has any open check.

Two markers sit on the decorator lines of a function or method. The parser
takes them out of the decorator list into `FunctionDecl::proof`; they are
not calls and change nothing at run time.

- `@verified` replaces `--must-verify`: every check of the function must be
  proved, and an open one reports `AU5122`. The flag is removed under the
  clean-slate policy of ADR-0057.
- `@trusted("reason")` skips the body. Callers are still verified against
  the contract, which stays a runtime check on entry and return, so a body
  that breaks its `ensures` stops the run rather than misleading a caller.
  The reason must be a non-empty string literal. A build that removes
  proved checks proves no site in a trusted body, and when the body holds
  a check a build removes even unproved (a lemma call's `requires`), it
  keeps every check of the program.

A `spec def` takes no marker, and a `lemma def` cannot be trusted, which
would make it an axiom. Misuse reports `AU2150`.

A `todo` line is a stub body. It lowers to `assert False` with a fixed
message, which the checker treats as the end of every path, so a function
with a result needs no `return` after it. A run that reaches it stops with
`AU4001`. The verifier reports it as a `todo` check (`AU5150`) whose outcome
is not modeled, and adds the fact that the path does not reach it, so code
after it and the function's `ensures` are not reported. Callers are
verified against the stub's contract.

A whole body the verifier cannot follow is reported as a `function body`
check rather than an `assert`, so it makes its function runtime-checked
rather than failed.

`aura verify` prints a line of status counts after each summary, and
`--report` prints each function's status and the proved share. The JSON
report adds `function_statuses`, `status_counts` and `todo`; the schema
stays at version 1 until the report v2 of phase 1's second part.

## Consequences

- The summary has one more line, and `--must-verify` is gone.
- `todo` alone on a line is reserved as a statement.
- The status is what phase 2 gates `aura build` on: at level `contracts`
  a failed function fails the build.

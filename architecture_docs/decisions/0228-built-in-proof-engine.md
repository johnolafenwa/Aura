# ADR-0228: A built-in proof engine answers checks before the solver

Status: Accepted.

## Context

Aura is becoming a proof-driven language (checkpoint 70, ADR-0220):
contracts come first and the verifier checks code against them on every
build. Every check used to cost a round trip to an external SMT solver,
and the answers depended on Z3's wall-clock limits, its process staying
healthy, and its presence on the machine. Most checks are simple: integer
bounds, overflow of sums of bounded values, list indexes against lengths,
equalities between names for the same value. John chose (decision 4 of the
proof-driven plan, 2026-12-02) to write our own engine for this fragment
rather than embed an existing one, and to keep Z3 for the rest.

## Decision

A new crate, `aura-proof`, reads the SMT-LIB text the verifier already
writes for each check (declarations, facts, and the query with the negated
goal) and tries to show it has no solution:

- terms are read into a hash-consed arena with `let` and `define-fun`
  expanded, and sorted as `Int`, `Bool` or another sort kept by name;
- formulas are put in negation normal form over three literals: a boolean
  term, an equality of terms of an uninterpreted sort, and a linear integer
  constraint (`e <= 0`, `e = 0`), with `ite`, `abs`, and `div` and `mod` by a
  numeral replaced by their definitions;
- a case split over the disjunctions, with unit propagation, ends each
  case with a theory check: congruence closure over every term, then the
  general simplex method (Dutertre and de Moura) over exact `i128`
  rationals on the classes of integer leaves, with branch and bound for
  integrality at the leaves of the split;
- array reads of written or constant arrays get the read-over-write axiom
  as the search finds them, stated about the read of the written array
  itself so it holds in every case, and the search starts again;
- only the facts that share constants with the query, directly or through
  other such facts, are used.

Everything else (quantifiers, strings, floats, bit vectors, nonlinear
products) is an opaque term. The engine answers `Proved` or `Unknown`,
never "failed": a check it cannot prove goes to the solver as before, and
counterexamples still come from the solver. Text it cannot read, an
overflow of its `i128` arithmetic, or its deterministic work budget (case
splits, pivots, branches and terms looked at, never time) turns into
`Unknown`, which can only weaken it.

`aura verify --engine on|off|check` (default `on`, or `AURA_PROOF_ENGINE`)
selects it. `check` asks the solver about every check as well, and a check
the engine proved and the solver refuted is undecided and reported as
`AU5123` with "the built-in proof engine proved it". The proof cache key
records whether the engine took part. The JSON report counts
`engine_proved`.

## Consequences

- On the 1,111 fixture and example files with 8,345 checks, the engine
  proves 88% of the checks Z3 proves, with no solver call, and disagrees
  with Z3 on none. Building that replay found one unsound rule before it
  shipped (an array axiom stated about the read instead of the write),
  which is why the cross-check mode exists and runs in CI.
- Removing proved checks now also trusts the engine. The cross-check in CI,
  a Gemini soundness review of the crate, and the differential tests of
  phase 2 cover it.
- Refinement types (`T where cond`, ADR-0229) desugar to the same
  obligations, so they are settled by the engine first.
- Not yet in the engine: quantifier instantiation, skolemizing a negated
  `forall` in a goal, theory propagation between arithmetic and
  congruence, and counterexamples. They are the next steps when a measured
  share of checks needs them.

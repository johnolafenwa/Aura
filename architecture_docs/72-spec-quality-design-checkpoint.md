# Checkpoint 72: Spec Quality

Phase 4 of the proof-driven roadmap (checkpoint 70) asks whether a proved
contract says enough. A contract that promises nothing is easy to prove, so
a proof is only as useful as the contract behind it. This checkpoint covers
three parts of that phase: spec-quality lints, `example` clauses, and
`aura spec`. Spec mutation testing (`aura verify --mutate`) is checkpoint 78,
and contract-generated tests (`aura test --contracts`) are tracked apart.

Numbers: ADR-0231 to ADR-0234, this checkpoint, diagnostics AU5170 to
AU5179, AU2156 to AU2159, AU2163 and AU2164.

## Spec-Quality Lints (ADR-0231)

Four lints run inside `aura verify` over the functions of the entry module.

| Code | Name | Fires when |
| --- | --- | --- |
| AU5170 | `missing-contract` | A public function has no `requires` or `ensures`, and inherits none from a trait. |
| AU5171 | `ensures-ignores-result` | An `ensures` reads only inputs: no `result`, no `mut` parameter, no `self` the method may change. |
| AU5172 | `vacuous-ensures` | An `ensures` holds with the body replaced by any result of its type. |
| AU5173 | `unused-requires` | Every check of a proved function stays proved with one `requires` left out. |

The first two read the declaration. The last two ask the solver, with a
2 second limit per query and the proof cache. A lint is raised only on a
proof, so a query that runs out says nothing.

- `main`, `test_*`, names that start with `__`, `spec def`, `lemma def`,
  generated example functions and clauses from refinement types are exempt.
- A contract that can never hold (`AU5120`) raises no vacuity lint.
- `@allow("name", ...)` above a function turns lints off for it. A bad
  `@allow` line reports `AU2156`.
- `verify::Options::spec_lints` is `Off`, `Warn` or `Error`. The level in
  `Aura.toml` maps `off`, `contracts` and `strict` onto it. `aura verify`
  warns by default, `--strict` makes each lint an error that fails the run,
  and `--no-lints` runs none. `Options::solver_lints` turns off the two
  solver lints for a fast build.
- The JSON report gains a `lints` array. Warnings render as `warning[...]`.

## Example Clauses (ADR-0232)

`example condition` sits with a function's `requires` and `ensures`. The
condition is a `bool` expression that calls the function on concrete values.

- The parser turns each example into a hidden module-level function
  `__aura_example_<n>_<function>` that binds the condition and asserts it.
  The assertion's message starts with `` `example`: ``.
- `aura verify` checks the example against the contracts it calls, not
  against the body. Each call proves its callee's `requires`, then the
  verifier asks whether the contracts rule the example out. A proof of that
  is `AU5174`, with fix category `fix-example`; inputs that break it show
  the example can hold. The check is reported as an `example` obligation of
  `name (example)`.
- `aura test` runs every example as a test case named
  `file::example name (line N)`. With no inputs it also runs the examples of
  the modules under `src/`.
- An `example` in a loop or a trait method reports `AU2157`. One in a class
  body or a local `def` is a syntax error.

## `aura spec` (ADR-0233)

`aura spec <file or dir>` checks contracts without bodies. Each function's
entry contract must be able to hold, each example must agree with its
contracts and meet the `requires` it calls, and the lints that read no body
run. The unused-requires lint needs a body and is left out. Bodies may be
`todo` stubs, and the summary counts them. Undecided checks do not fail the
run. A contradicted example, an impossible contract, or a lint at `--strict`
does.

## Deferred

- AU5175 to AU5179, AU2158, AU2159, AU2163, AU2164 and ADR-0234 stay
  reserved for follow-ups: a lint for an `ensures` weaker than a sibling's,
  examples with expected traps, and editor code actions for the lints.
- Examples on local `def`s are not parsed as clauses.

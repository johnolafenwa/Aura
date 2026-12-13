# Verifier coverage leftovers

Date: 2026-12-13

## Goal

Teach `aura verify` the forms ADR-0210 left not modeled: `sum`, nested
comprehensions, escaping closures, generator item contracts, dict values
that are lists or objects, local function contracts, and `Result` payload
contracts. Numbers: ADR 0235 to 0237, checkpoint 73, AU5180 to AU5184.

## Work Completed

- Running totals (`verify_totals.rs`): a loop that only adds to an `int64`
  local gets a `partial(k)` function, an exact recurrence for the first 16
  passes, and bounds from each integer literal in the facts (up to 8) and
  from the least and most step. `sum` lowers to such a loop.
- Facts stated after a loop pass can apply to checks inside it
  (`Obligation.late`), so the totals reach the loop's own checks.
- Dict values that are objects or lists live in a store indexed by the key
  (int) or by `key_index(k)` (str, with pairwise distinctness facts).
  A dict parameter's object values keep their class invariant.
- `match` expressions and `Result.is_ok()`/`is_err()` in contracts.
  Parser fix: `y = match ...` followed by an `if` statement parsed the `if`
  as a conditional expression (AU1101).
- Local `def` contracts: parsed before the body, checked by sema (no
  `old`, `example`, or `decreases`), lowered as runtime checks, and used
  by the verifier at each call.
- Lambdas and local functions passed where a contracted callable alias is
  expected are checked once against the alias contract.
- Generator `ensures` (ADR-0236): each `yield` checks the clause on the
  item; a caller that steps the generator a call made assumes it for each
  `Step.Item`. The unused-requires lint skips generator wrappers.
- Lint runs stop at the first open check (`solve(..., until_open)`).
- Total facts are kept apart (`Exec::second_try`): a check is asked with
  them first for 500 ms, then without; three failed tries end them for the
  function. `lazy_reached` and `unmodeled_cause` use symbol indexes instead
  of rescanning every fact. Before this, the bank_ledger benchmark took
  195 s to verify (main: 1 s); now about 3 s.
- ADR-0235, ADR-0236; manual pages `verification.md` and `contracts.md`;
  book chapter 10.4.

## Verification

- `cargo test -p aura-compiler --lib`: all pass except
  `package_io_helpers_cover_local_error_paths`, which fails only when the
  cloud runs as root.
- Sweep of the 114 examples, fixtures and benchmarks that use `sum`,
  `yield` or `Result` contracts against main: no new failed contract
  checks; total `aura verify` time 359 s on main, 387 s here.
- New tests in `verify_leftovers_tests.rs`, each with a refused unsound
  case: unbounded sums fail their overflow check, an overwritten dict value
  is not the old one, a wrong `match` ensures fails, a local function that
  breaks its contract fails, a lambda that breaks the alias contract fails,
  a generator local reassigned on one path gives no facts, a generator that
  yields outside its clause fails and traps.

## Follow-Up

- Nested comprehensions stay not modeled (sound: reported as AU5104).
- `sum` of a literal list, `d[k].append(x)` through a borrow, closures
  that capture by reference, and generator locals passed to other
  functions stay not modeled.
- Reserved and unused: ADR-0237, checkpoint 73, AU5180 to AU5184.

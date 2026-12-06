# ADR-0225: The verifier looks for a bundled solver first

Status: Accepted.

## Context

Proved by default (ADR-0224) means every machine must give the same answer,
so release archives ship a pinned Z3 (checkpoint 70, decision 2). The
archive puts it in a `solver` folder next to the `aura` executable. The
verifier found its solver only through `--solver`, `AURA_SMT_SOLVER` and
`PATH`.

## Decision

The solver is, in order:

1. the program `--solver` names;
2. the program `AURA_SMT_SOLVER` names;
3. `z3`, then `cvc5`, in the `solver` folder next to the running `aura`
   executable, and next to the file it links to when it is a link (so a
   package manager's `bin/aura` link finds the folder beside the real file);
4. `z3`, then `cvc5`, on `PATH`.

The folder only goes in front of `PATH` in the search, so a cross-check's
second solver is found the same way. On Windows the names carry `.exe`.

When no solver is found, `aura verify` stops with `AU5103` as before. A
build does not stop: the built-in engine answers alone and the build prints
`AU5152` (ADR-0224). The proof cache keys on the solver's version line, so
answers from the bundled Z3 and from another one are kept apart.

## Consequences

- An unpacked release verifies with the pinned Z3 and needs nothing on
  `PATH`.
- A developer build finds whatever solver is on `PATH`, as before.

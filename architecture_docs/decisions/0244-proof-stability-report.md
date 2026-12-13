# ADR-0244: The proof stability report

Status: Accepted.

## Context

ADR-0222 fixed Z3's seeds at 0 and replaced wall-clock limits with a
resource budget, so a run gives the same answers on every machine. A proof
can still depend on that exact seed and budget: the next Z3 release, a
reordered fact or an unrelated edit can lose it. Authors need to know
which proofs are fragile so they can add a hint.

## Decision

`aura verify --stability` (`Options::stability`) asks Z3 again about each
check it proved in a reported function, except checks the built-in engine
proves and example checks. It asks five times, each on a solver of its
own kept across functions: seed 0 at the full limit (a fresh baseline in
the same question order), seeds 1, 2 and 3 at the full limit, and seed 0
at half the limit. `Solver::start_seeded` sets the seed. A check that any
variant does not prove is listed in `Report::unstable` with the variant
names and gets warning `AU5165` ("proof depends on solver luck"). The
check stays proved and the run's exit status does not change. JSON adds
`unstable` (check `id` and `variants`) and the text summary counts them.
With cvc5 as the solver the report is empty.

## Consequences

A stability run asks about five times as many questions, so it is meant
for releases and nightly jobs. The report is a warning, not a proof
property: a check reported stable can still change with another solver
version.

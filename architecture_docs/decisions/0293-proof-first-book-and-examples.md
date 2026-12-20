# ADR-0293: The book and the examples are proved at strict

Status: Accepted.

## Context

Phase 8 of the proof-driven plan (ADR-0220) asks for the book, the examples
and the standard library to be written proof first, before `strict` becomes
the level of new packages. On main at f931c6fd, 219 of the 475 compiling
book listings and 76 of the 221 example programs did not pass
`aura verify --strict`: about 700 overflow checks, 190 checks the verifier
does not model, 57 public functions with no contract, and a few listings
whose prose said a program runs and traps although `aura run` now refuses it
at the default level.

## Decision

- Every compiling ```` ```aura ```` block in `docs/book` and every program
  under `examples/` (a package directory, or a loose file outside one) must
  pass `aura verify --strict`: each function proved or `@trusted` with a
  reason, and no spec lint. `scripts/check_doc_examples.py --verify` checks
  this in the Docs workflow, with the bundled Z3 version.
- A book listing that exists to show a proof failing or a program trapping
  is fenced ```` ```aura verify-fail:AUxxxx ```` with the first code
  `aura verify --strict` reports, so the marker cannot go stale.
- Fixes prefer real contracts (bounds that fit the domain, loop and class
  invariants), then small restructures, then `@trusted("reason")` where the
  verifier does not model the check (tensor layer shapes, Duration
  arithmetic, file and queue contents). `examples/freestanding/kernel` is
  exempt: it is checked by `aura verify --freestanding`.
- Other manual pages are not verified: they often show the verifier's limits
  on purpose.

## Consequences

The book teaches contracts from chapter 3 on, and its listings are programs
an agent can copy into a `strict` package. A verifier change that loses a
proof fails the Docs workflow. The workarounds for verifier gaps found on the
way are listed in the C13 findings note, so a later verifier fix can turn a
`@trusted` back into a proof.

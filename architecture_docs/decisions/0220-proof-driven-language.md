# ADR-0220: Aura is a proof-driven language

Status: Accepted 2026-12-02.

## Context

Aura has had contracts and a static verifier since checkpoint 23, but
verification is a separate command that most code never runs: `aura build`
does not verify, 44 of about 3,980 `.au` files in the repository have
contracts, and nothing reports which checks were left unproved. Most code is
now written by agents, which produce plausible code faster than anyone can
review it. A contract that a machine checks on every build is the cheapest
reliable review.

## Decision

Aura is a proof-driven language. A function is written contract first: the
proof statements (`requires`, `ensures`, invariants and, later, refinement
types) come before the body, and the build checks the body against them.

A proof is a contract checked automatically by the built-in engine or an SMT
solver. Aura is not a proof assistant: programmers do not write proof terms
or tactic scripts. When an automatic proof needs help, the help is Aura
statements (invariants, `assert`, `lemma def`, ghost values, later `calc` and
`by`).

[Checkpoint 70](../70-proof-driven-design-checkpoint.md) defines the
vocabulary, principles, levels and phases. The owner accepted these
decisions:

1. The default level `contracts` fails the build when a written contract
   clause is not proved. `strict`, which also requires every implicit check,
   becomes the default for new packages in phase 8.
2. Releases bundle a pinned Z3.
3. Refinement syntax is `T where cond`, with `self` in aliases and fields.
4. Aura writes its own built-in engine; Z3 remains the fallback.
5. A missing contract is a warning, and an error at `strict`.
6. Release builds remove proved checks by default once differential tests
   pass.
7. ADR-0057 applies: no compatibility mode; `--no-verify` is the escape.
8. Docs say "proof-driven" for the workflow and "proved" for results.
9. 0.19 ships phases 1 and 2, 0.20 ships phase 3.

## Consequences

- New language, tooling and docs work is judged by the checkpoint's
  principles, chiefly: no silent gaps, proved by default, and one proof
  pipeline.
- Positioning, the README and `AGENTS.md` state the identity. User pages
  describe only what the compiler does today.
- New Aura source in the stdlib, examples and book is written contract first.
- Existing programs will break when verification joins the build. The
  clean-slate policy accepts this.
- ADR-0221 to ADR-0249, checkpoints 71 to 79 and diagnostics AU5150 to
  AU5199 and AU2150 to AU2169 are reserved for this programme. Checkpoint 70
  lists which phase holds which numbers.

Completion: this ADR is a direction. Each phase's own ADR names its tests.

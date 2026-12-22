# Strict by Default

Phase 8b of the proof-driven plan: the book and the examples are proved at
`strict`, and then new packages start there. ADR-0293 and ADR-0294 record
the decisions.

## Checked Before the Flip

- `python3 scripts/check_doc_examples.py --verify` proves each complete book
  listing and each example.
- Each program that a chapter saves to a file was replayed in a package made
  by `aura new`, with the `aura run`, `aura build` and `aura test` commands
  the book shows. The multi-module program of chapter 12 was put together
  from its listings and built at `strict`.
- Listings that trap on purpose now run with `--no-verify`.
- Chapter 19 lowers its package to `contracts` while the runner is being
  written, and puts `strict` back once every check is proved.

## Gaps Left

- `fragment` listings are not proved in CI. Checking them needs a script
  that builds the package a chapter describes.
- The verifier reports a few checks as failed that hold at run time, such as
  `Duration.ms` of a negative number. In a strict package these need a
  `@trusted("reason")` or a small rewrite.

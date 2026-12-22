# ADR-0294: New packages are strict

Status: Accepted.

## Context

ADR-0220 makes `strict` the default for new packages in the last phase of
the proof-driven plan. The conditions for it hold: the standard library is
proved at `strict` (ADR-0290), and so are the book and the examples
(ADR-0293).

## Decision

- `aura new` writes `[verify] level = "strict"` in `Aura.toml`. The
  generated program and test pass at that level.
- The level is written in the manifest and not implied. A reader sees it in
  the file, and one edit changes it.
- `Level::default()` stays `contracts`. A manifest with no `[verify]`
  section and a file outside a package keep it, so existing packages and
  single-file scripts build as before.
- `--no-verify` skips the step once. The book uses it to show what a trap
  prints at run time.

## Alternatives

- **`strict` for every manifest with no `[verify]` section.** This would
  stop packages that build today, with no change to their files.
- **`strict` for loose files too.** A script would need contracts before its
  first run.

## Consequences

In a new package, a public function with no contract is an error
(`AU5170`), and a check that is not proved stops `aura run`, `aura build` and
`aura test` (`AU5151`).

The VS Code extension builds a program for the debugger with `--no-verify`.
A program worth debugging often has an open check, and a strict package
would refuse to build it.

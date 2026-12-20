# ADR-0303: `aura lint` reports warnings from checked programs

Status: Accepted

## Decision

Add `aura lint [paths...]`. It reads only files that check, and reports
findings as ordinary `Diagnostic` values with severity `warning`, or
`error` for a rule set to `deny`. The rules live in
`aura_compiler::lint`, so the language server can reuse them.

- Each rule has a stable code, a kebab-case name and a default level
  (`allow`, `warn`, `deny`). Lint codes are `AU2270` to `AU2289`.
  `AU5001`, the editor's unused-local warning, is also the
  `unused-variable` rule. `AU1230` reports invalid settings.
- Levels come from the defaults, then the `[lint]` table of the nearest
  `Aura.toml` (`allow`, then `warn`, then `deny`), then the command line
  in order. `all` and `warnings` select several rules.
- `@allow("rule")` on a function and a `# aura: allow(rule)` comment on
  or above a line turn a rule off locally. `@allow` shares its name list
  with the spec lints of ADR-0231.
- Rules read three sources: the syntax tree, identifier tokens (for
  names used anywhere, including inside f-strings), and the editor
  analysis (for reads of locals and parameters).
- An unused import is reported only if the file still checks without it.
  This keeps token scanning from reporting an import whose effect the
  source does not spell.
- `--fix` applies `machine-applicable` edits, re-lints, and does not
  write a change after which the file stops checking.
- `--format json` prints one document on stdout with the compiler's
  diagnostic schema version 1, a `rule` field per finding, and a summary.

## Consequences

Warnings and multi-error reporting in the compiler itself are separate
work. When the compiler gains warnings of its own, `aura lint` can merge
them into the same report without a schema change, because each finding
already carries a severity. A finding that a later compiler warning
duplicates should keep one code.

The rules are deliberately conservative: a false warning teaches people to
ignore the tool. Rules that need type information beyond the analysis,
such as an always-true comparison of unsigned values, are left for later.

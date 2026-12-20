# ADR-0303: `aura lint` reports warnings from checked programs

Status: Accepted

## Decision

Add `aura lint [paths...]`. It reads only files that check, and reports
findings as ordinary `Diagnostic` values with severity `warning`, or
`error` for a rule set to `deny`. The rules live in
`aura_compiler::lint`, so the language server can reuse them.

- Each rule has a stable code, a kebab-case name and a default level
  (`allow`, `warn`, `deny`). Lint codes are `AU2271` to `AU2289`, plus
  the compiler warnings below.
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

## Amendment (2026-12-20): one code per finding

Multi-error reporting (ADR-0260 to 0264) gave the compiler the warnings
`AU2200` (unused import) and `AU2201` (unreachable statement), which
overlapped the lint rules first numbered `AU2270` and `AU2273`. Those two
lint codes are withdrawn before any release used them. The
`unused-import` and `unreachable-code` rules now use `AU2200` and
`AU2201`, and `aura lint` takes the compiler's findings for them (and for
`AU5001`) instead of finding them again. Lint still confirms an unused
import by re-checking the file without it, and still attaches its fix.
In the other direction, the compiler honours the lint's suppressions for
these three rules: `@allow`, `# aura: allow(...)`, and `allow` in the
package's `[lint]` table. `aura lint` honours the compiler's
`# allow(CODE)` comment for every rule.

# Lint And REPL Design Checkpoint

This checkpoint covers `aura lint` (ADR-0303) and `aura repl`
(ADR-0304).

## Lint

- `crates/aura-compiler/src/lint.rs` holds the rules, the settings and
  the fix applier. `crates/aura/src/lint_command.rs` is the command.
- A file must check first. A check error is the only finding for that
  file and fails the command.
- Rules by source of truth:
  - Syntax tree: unreachable code, bool comparison, constant condition,
    self-assignment, redundant `pass`, naming, `todo` stubs.
  - Identifier tokens outside import lines plus words inside f-strings:
    unused imports, unused private functions.
  - Editor analysis occurrences: unused locals (`AU5001`) and unused
    parameters, whose reads point at the parameter's place.
- Suppression: function `@allow` names cover the lines up to the next
  declaration or top-level statement. Comment suppression covers its own
  line, and the next line when the comment stands alone.
- Unused-import findings are confirmed by checking the file again without
  the import or name. This costs one check per candidate.

## REPL

- `crates/aura/src/repl_command.rs`. The session is source text, and each
  input is a full check and run of the session program.
- Input continues while brackets or a triple-quoted string are open, or a
  block opened by `:` or a decorator has not been closed by an empty line.
- With stdin not a terminal there is no prompt, and the exit status is 1
  if any input failed, so scripts can drive the REPL.

## Numbers

ADR-0303 to ADR-0305, checkpoint 96, `AU2270` to `AU2289` and `AU1230`
to `AU1239`. Used: ADR-0303, ADR-0304, `AU2271`, `AU2272`, `AU2274` to
`AU2280`, `AU1230`, `AU1231`. `AU2270` and `AU2273` were withdrawn
unreleased on 2026-12-20: those rules now report the compiler's `AU2200`
and `AU2201` (see the ADR-0303 amendment). Do not reuse the two codes.

## Follow-up

- Show lint findings in the language server.
- Done 2026-12-20: the compiler's warnings are the `unused-import`,
  `unreachable-code` and `unused-variable` rules, reported once under the
  compiler's codes. The editor does not yet apply a package's `[lint]`
  `allow` levels to them (comments and `@allow` it does).
- A REPL that keeps runtime state instead of replaying.

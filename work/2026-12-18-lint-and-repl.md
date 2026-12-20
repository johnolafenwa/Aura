# Lint Command And REPL

## Goal

Add `aura lint` and `aura repl` (piece C16 of the 2026-12-17 work split).
Keep lint ready to merge the compiler's own warnings when multi-error
reporting lands.

## Work Completed

- `aura_compiler::lint`: twelve rules (`AU5001`, `AU2270` to `AU2280`),
  `LintSettings` from `[lint]` in `Aura.toml` and the command line,
  `@allow` and `# aura: allow(...)` suppression, `apply_fixes`.
- `aura lint`: human and JSON output, `--fix`, `--allow`/`--warn`/`--deny`,
  `--rules`, exit status 1 on errors and 2 on usage errors.
- `aura repl`: session replay, expression echo, `:help`, `:show`, `:type`,
  `:undo`, `:reset`, `:load`, `:quit`, `--load`, prompt-free piped mode.
- `@allow` accepts lint rule names as well as spec lint names.
- Registry entries for the new codes. Manual, diagnostics page, book
  appendix D, CHANGELOG, ADR-0303, ADR-0304, checkpoint 96.

## Verification

- `cargo test -p aura-compiler --lib lint::tests` (33 tests).
- `cargo test -p aura --bin aura repl_command` (8 tests).
- `cargo test -p aura --test lint_repl_command` (12 tests).
- `aura lint examples` reports 9 warnings over 233 files, all real, and
  check errors only for the two freestanding kernel modules, which need
  `--freestanding`.

## Follow-Up

- Lint findings in the language server and VS Code.
- Merge compiler warnings into the lint report after the multi-error work.
- A REPL that keeps runtime state instead of replaying statements.
- The examples' nine lint warnings are left as they are.

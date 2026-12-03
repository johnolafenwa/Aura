# HTML API Docs And Package Formatting

## Goal

Generate an offline HTML API site for a package. Let packages choose the
formatting settings shared by `aura fmt` and Format Document.

## Changes

- `aura doc --html DIR` uses checked public declarations and a local search
  index. Signatures link to documented types, and source views have numbered
  lines. Markdown and JSON keep their existing output modes.
- `[fmt]` in `Aura.toml` sets reflow, indentation, quote style, trailing
  commas, and import sorting. `aura fmt --check` uses the package settings.
  The language server reads the same settings.
- `examples/tooling/package_docs` runs through the interpreter and the CLI
  formatting and documentation tests.

## Verification

The three CLI regressions failed against the baseline for the expected
reasons. The CLI did not recognize `--html`, the language server ignored
the manifest, and `fmt --check` rejected the example's two-space style.
`npm run check:format`, `npm run check:audit`, and the binary-size
comparison script's eight unit tests passed. The documentation checker
passed all 1,230 blocks. The language-server suite passed all 189 tests
with a writable XDG cache. The new Markdown dependencies use MIT or a
choice of MIT and Apache 2.0.

## Follow-Up

Import sorting is opt-in. It leaves conditional suites, multi-line
imports, and comments in place. Site search indexes modules and public
declarations, with the corresponding source files available offline.

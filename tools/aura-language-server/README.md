# Aura Language Server

This package is the Aura Language Server Protocol (LSP) implementation. It is
a thin JavaScript transport. Semantic analysis comes from the Aura compiler.

The server provides:

- completion items
- member completion after `.`
- document symbols
- hover
- go-to-definition
- errors, warnings and quick fixes by source file
- signature help, references, and rename
- whole-document formatting

Compiler-backed analysis supplies all of these. It also covers:

- target-specific suites reported as unnecessary hints. Editors can dim their
  source and still navigate to identifiable declarations inside them
- contextual lambda parameter scope, captured-name navigation, callable hover,
  and closure ownership diagnostics
- progressively scoped comprehension targets, including hover, exact
  go-to-definition, nested-clause completion, and owned result-type inference
- incomplete comprehension clauses and filters, which keep exact `AU1101`
  diagnostics, broad recovery completions, and safe empty hover responses
- owned list and str slices, with compiler-owned result types, exact endpoint
  diagnostics, retained-source ownership analysis, and hover and navigation
  for names inside base and endpoint expressions
- incomplete or reserved slice forms, which keep the compiler's exact `AU2005`
  step and assignment guidance with no JavaScript-side reinterpretation
- global numeric `Array[T]` constructors, members, multidimensional indexing,
  first-axis slices, operator result types, and exact compiler-owned dtype and
  shape diagnostics
- extern C and opaque-handle symbols, hover, definitions, completions, and
  package-authorization diagnostics
- declaration docstrings: hover shows the normalized docstring after the
  signature, completion items carry the first docstring line as Markdown
  documentation, and signature help shows the docstring and each parameter's
  `Args:` entry

## Compiler Service

The server starts one persistent compiler service:

- `aura lsp`

Requests and responses are newline-delimited JSON. Each carries the
compiler-owned `semantic_interface_version: 20`. Every request must include
that exact field:

```json
{"id":1,"semantic_interface_version":20,"method":"analyze","path":"/absolute/app.au","source":"print(1)\n"}
```

This identity is separate from the numeric schema version of the public
diagnostic document. If the compiler reports a missing or different semantic
identity, the transport:

- rejects and disposes that compiler
- invalidates all cached document analysis
- uses lexical recovery for the failed request

Responses are bounded to 16 MiB. With a matching compiler, the server:

- caches analysis per document version
- debounces changes
- cancels obsolete completion work
- guards asynchronous responses by document version
- invalidates only changed documents and their dependents
- sends the unsaved text of other open documents as `overlays`, so a document
  is checked against the buffers it imports
- refreshes importers on `workspace/didChangeWatchedFiles`, along with any
  document whose last check failed

The compiler reports discarded suites in an optional `inactive_lines` array.
Each `{start, end}` pair uses zero-based line numbers and excludes `end`.
A saved change to `Aura.toml` refreshes open documents.

The compiler's `dependencies` list names every source file an analysis read,
including the files read before a failed check. The server keys dependents by
that canonical path, so a linked path to the same file still refreshes them.

## Freestanding Workspaces

Set `aura.freestanding` to `true` in VS Code to check, navigate and verify
freestanding code. Other clients can start the server with
`AURA_LSP_FREESTANDING=1`. Hosted checking is the default.

The server sends `"freestanding": true` on compiler service requests in this
profile. The compiler resolves imports and unsaved buffers with the same
package permissions as a build.

## Positions

Compiler analysis and completion use UTF-8 byte offsets within a line. LSP
positions count UTF-16 code units. The bridge converts at the protocol
boundary:

- hover, definition, diagnostic, related-span, and symbol ranges convert with
  the text the compiler analyzed
- a definition in another file converts with that file's overlay or disk text
- a completion position converts to a byte offset before the request

Signature help, references, and rename already take and return UTF-16
positions, so the bridge forwards them unchanged.

## Diagnostics

The server publishes all errors and warnings for each file. An open file
uses its own analysis. A closed import shows the combined reports from its
open importers. Rechecking clears diagnostics that no longer apply.

Use the editor's Quick Fix command on a diagnostic to see suggested edits.
A preferred action applies the compiler's machine-applicable edits together.
Each edit uses the source range in the file that owns the diagnostic.

Compiler diagnostics keep their stable `AU####` code, related source spans,
notes, help, and machine-applicable edits through the LSP mapping. The bridge
does not classify or recreate semantic diagnostics on its own.

`Diagnostic.data` also carries the compiler-owned `call_frames` and
`task_ancestry` arrays. Compiler responses always include both.

- Frame spans use zero-based `line`, `start_character`, and `end_character`
  coordinates.
- Each frame keeps its optional `file_path`.
- The bridge does not parse human backtrace notes or reconstruct paths or
  ancestry.
- Compile-time diagnostics normally carry empty frame arrays. The populated
  shape is available to editor workflows that present runtime diagnostics.

A failed structured assertion may also carry an optional `assertion_operands`
array in `Diagnostic.data`. Each operand keeps the compiler-owned `label`,
`type`, rendered `value`, and `truncated` flag. The field is absent when the
diagnostic has no captured assertion operands. The bridge does not infer or
re-render values.

## Lexical Recovery

If the compiler process cannot start, a lexical recovery layer provides only:

- recovered top-level declarations, extern C functions, opaque handles, and
  nested method declarations
- top-level keywords, builtins, and recovered declaration completions
- same-file hover and definition for recovered declarations

Recovery has no semantic diagnostics or member inference by design. Compiler
recovery normally handles incomplete buffers. The JavaScript layer is a
recovery layer, not a second Aura type system.

## Development

From the repo root:

- `npm ci`
- `scripts/install-llvm.sh`, then export the settings it prints
- `cargo build -p aura`
- `npm run check:lsp`
- `npm run test:lsp`
- `npm run coverage:lsp`

The build command provides `target/debug/aura` for work in this checkout.
The server uses it only when `AURA_LSP_USE_WORKSPACE_COMPILER=1` is set,
because running a binary or `cargo run` from an opened folder executes that
folder's code. Without the variable, the server uses `AURA_LSP_AURA_PATH` or
`aura` on `PATH`. To install the compiler-owned server binary on `PATH` for
any Aura workspace, run:

```bash
cargo install --path crates/aura --locked --force
```

That installs the `aura` executable. The editor launches its `aura lsp`
subcommand over stdio, so you never run `aura lsp` yourself.

The VS Code extension bundles this package's JavaScript transport, which
starts `aura lsp`. After you install or build `aura`, rebuild, package, and
force-install the transport so VS Code does not keep an older local VSIX:

```bash
npm run package:extension
code --install-extension tools/vscode-aura/aura-language.vsix --force
```

Then run **Developer: Reload Window**. For a workspace outside this
repository, put `aura` on `PATH` or set `AURA_LSP_AURA_PATH` to its absolute
path before you launch VS Code.

## Architecture

| File | Role |
| --- | --- |
| `src/server.js` | LSP transport and request handlers |
| `src/compiler_bridge.js` | Owns the persistent compiler process and the machine-readable request lifecycle |
| `src/document_state.js` | Caches analysis per document version and tracks dependents |
| `src/positions.js` | Converts between compiler byte offsets and LSP UTF-16 positions |
| `src/recovery.js` | Lexical recovery for when the compiler is unavailable, and nothing else |

Two rules shape the design:

- Diagnostics and navigation come from compiler-owned analysis.
- Recovery stays lexical, so semantic behavior has exactly one implementation.

## Signature help, references, and rename

The compiler owns these queries. The language server advertises signature
help, references, and rename with prepare support. It forwards the current
source and discards cancelled or stale responses. Rename edits include the
document version. The compiler refuses to rename builtins, keywords, and
imported-package definitions, and refuses any change that would collide or
change binding. There is no lexical rename fallback.

```sh
aura signature-help --line 5 --character 22 --stdin /project/main.au
aura references --line 4 --character 18 --include-declaration --stdin /project/main.au
aura prepare-rename --line 5 --character 7 --stdin /project/main.au
aura rename --line 5 --character 7 --new-name answer --stdin /project/main.au
```

Each command reads source from stdin and returns JSON.

| Query | Result |
| --- | --- |
| Signature help | The complete rendered contract, parameter labels, and the active parameter. This covers stored `Callable` and `TaskCallable` values, keyword-only slots, and `= ...` defaults. |
| References | Occurrence ranges. An unresolved query returns an empty array. |
| Rename | The selected range and edits, after the compiler rechecks that bindings are preserved. |

A refused signature-help or rename query returns `null`. These commands also
accept a source file in place of `--stdin <virtual-path>`. They never change
source files or package lockfiles.

## Formatting

The server advertises whole-document formatting. It sends the buffer to the
compiler service with the `format` method. The response is
`{"formatted": text}`, or `{"formatted": null, "error": message}` when the
source does not parse or formatter settings are invalid. The server replaces
the whole document with the formatted text. It returns no edits when the text
is unchanged, formatting fails, or the request is cancelled or stale.
The compiler reads the document's package `[fmt]` settings, as `aura fmt` does.

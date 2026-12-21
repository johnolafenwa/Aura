# Compiler Diagnostics

Collect independent errors in one invocation and give editors and agents
the same warning codes and source edits as the CLI. See the
[design checkpoint](../architecture_docs/85-multi-error-diagnostics-design-checkpoint.md).

The [manual](../docs/manual/diagnostics.md) covers error recovery, warning
policy, edits and report streams. The CLI reference and the first chapter
of the book show the commands. The CLI smoke test runs
[the example](../examples/tooling/diagnostics.au) with verification enabled
and checks that the line comment suppresses the unused binding warning.

## Verification

The combined compiler reported exactly ten independent errors in each
command. The seven CLI tests also cover JSON, warning denial, CRLF edits,
package repairs and a warning alongside a runtime trap. All 1,267
documentation examples and 206 language server tests passed. The example
proved its contract and printed `42`.

All 3,236 compiler library tests passed with and without instrumentation.
All 449 existing CLI tests passed. A package-wide check of the kernel
example exposed x86 instructions on ARM. The x86 declarations use a build
condition. The regression checks all three boards. Local freestanding builds
produced ARM, RISC-V and x86 objects.

All 1,918 runtime unit tests passed with temporary files on tmpfs. The
overlay filesystem failed the test for reading a resident file without
waiting. Clippy, formatting, the audit, identity tests, generated text
and native binary size checks passed.

The single-error API retains the original first diagnostic. Nine error
fixtures have independent faults earlier in the file than that diagnostic
when checking continues through later passes. The source-order regression
pins those additional locations without editing the fixtures.

## Follow-Up

Check the hosted workspace coverage and platform jobs before merging.

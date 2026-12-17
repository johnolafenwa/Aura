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

The documentation changes require the example smoke test, the documentation
example checker and the generated text check. Run the combined CLI and
editor checks after integrating the compiler changes.

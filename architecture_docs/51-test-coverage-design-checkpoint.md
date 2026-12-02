# Test Coverage Design Checkpoint

`aura test --coverage` counts executed source lines and control-flow outcomes.
The runner prints a table by file and writes a standalone HTML report to
`target/aura-coverage/index.html`. Use `--coverage-html <dir>` to change the
report directory and `--coverage-lcov <path>` to also write a tracefile.
Both output options require `--coverage`. JSON runs put the file totals in
`coverage.files` and preserve the existing test records and captured output.

The optional MIR pass uses statement locations already emitted for debug builds.
It adds line counters and splits control-flow edges to count their executions.
It preserves fall-through links used to prove exhaustive enum matches and
derives those counts from the later outcomes of the same chain.
If a decision's block has no statement marker, it inherits the nearest marker
on every entry path. A decision split into several blocks can have several
outcomes on its statement line. Counters follow lowered control flow, including
generated decisions. The report omits outcomes with no marker, constant Boolean
decisions, and matches with one enumerated outcome. The runtime tracks hits in the
collecting process, independently of Aura program output and user metrics.

Count the root package's loaded source and test modules, or the input file and
its local imports for a standalone run. Exclude standard-library and external
package code. Loaded functions can have zero hits. Files outside the compiled
module graph and non-executable lines are outside the denominator. Test
selection, discovery, setup and teardown follow the regular runner.

Invalid option combinations or missing paths exit with status 2. An output
write failure exits with status 1. Ordinary test failures still allow a report
of the executed lines and outcomes. Timed-out workers may produce partial hits
up to the point at which the runner takes its snapshot.

This checkpoint supports the MIR interpreter used by `aura test`. A native
coverage run needs a native test entry point, an exported counter helper in the
protected runtime symbol table, and a child-to-runner counter transport. To use
implicit MIR exactly as ordinary test runs do, expose a source-location variant
of `lower_implicit` in `mir.rs`. Statement and branch anchors already available
in debug MIR require no changes to the shared lowerer. A later implementation
can emit source decision spans explicitly in the lowerer to distinguish every
part of a compound condition. The coverage-off path keeps ordinary lowering and
execution.

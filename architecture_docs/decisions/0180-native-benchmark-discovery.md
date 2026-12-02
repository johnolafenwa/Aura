# ADR-0180 Native Benchmark Discovery

## Context

Aura needs a repeatable way to measure compiled code from a package. Results
must exclude compilation and native process startup, and a run should require
no new language syntax.

## Decision

Identify active module-level `bench_*` functions by name in dedicated benchmark
files. Accept parameterless functions that return `None` and functions that
take and return an `int64`. Feed a run-time seed through the integer variant
and use its result after timing so the measured work has an observable result.

Generate the entry point in memory and compile it with the regular release
build pipeline. Measure batches using the monotonic clock within the child.
Report a median and interquartile spread. Key saved comparisons by the same
source path and function name shown in the report.

## Consequences

Private benchmarks can call private helpers in the same module. Benchmarks
can import ordinary package code under the usual visibility rules. The
benchmark command and report use no new runtime API. Measurements include the
generated loop and function invocation overhead.

## Verification

The CLI integration tests exercise the maintained example through native
release discovery, saving, comparison and the threshold exit status.
[Bench command tests](../../crates/aura/tests/bench_command.rs)

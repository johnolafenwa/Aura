# Benchmark Runner Design Checkpoint

2026-12-02

## API

`aura bench [--cfg name[=value]] [-k <substring>] [--json] [--save <name>] [--compare <name>]
[--fail-threshold <percent>] [path ...]` walks Aura source files and discovers
active module functions named `bench_*`. With no path, it walks `tests`.
Put benchmark files under a package's `src` or `tests` directories. Each
benchmark is either `def bench_name() -> None` for work with effects or
`def bench_name(seed: int64) -> int64` for work that returns a value to an
observable checksum. One invocation of the function is one iteration.

Append a generated Aura harness to the source in memory and build it through
the native release pipeline. Keep the original module path for imports and
diagnostics. Choose each benchmark in its own child process, use the existing
monotonic clock inside that child, and exclude compilation and process
startup from the samples. Increase the batch size until it spans 10 ms or
reaches 1,048,576 iterations. Run three warm-up batches and 15 timed batches.
Report median nanoseconds per iteration and the difference between the upper
and lower quartiles. Report the total number of timed iterations.

Print cases in canonical path and function-name order. The filter is a
case-sensitive substring of `path::bench_name`. JSON has a schema version
and an ordered benchmarks array. Store named JSON baselines under
`.aura/bench` in the current directory. Match baseline entries by canonical
name. Report a percentage change when a matching baseline median is greater
than zero. Baseline comparisons across different machines or configurations
can reflect differences in the environments.

## Errors

Invalid flags or baseline names produce a usage error. A threshold requires
a comparison and a finite, nonnegative percentage. An empty selection,
invalid benchmark signature, source/build error, child failure, and
unreadable, malformed, or unwritable baseline produce a command error. The
regression gate exits 1 after reporting when any comparable benchmark
exceeds the threshold. A benchmark with no comparable baseline still
appears in the report.

## Scope

Benchmark files declare functions and have no `main` or executable
top-level statements. The native backend selects `main` by name, so a
benchmark harness and an application entry point use separate source files.
The runner measures whole function invocations. Manual timing regions,
setup and teardown callbacks, profiling, and statistical significance
tests are outside this design.

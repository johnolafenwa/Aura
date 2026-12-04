# Native Benchmarks

## Goal

Add a CLI command for native benchmark measurement and saved regression
comparisons. Work takes place on `codex/bench`.

## Work

The command builds a temporary harness with the regular native release
pipeline. It discovers `bench_*` functions from the active source
declarations and runs each selected benchmark in its own process. Each
result reports the median, interquartile spread, and timed iteration count.
The CLI can save and compare versioned JSON baselines.

## Verification

The CLI tests failed on the baseline before the command was wired in.
Three CLI tests pass on Linux, covering release-profile discovery, CRLF
input, the maintained example, JSON and human output, regression status,
and invalid declarations and baselines. The tests pass with a native
runtime archive beside the CLI, as in a release installation. The example
also runs through the source checkout's native build path.

All 72 core library tests, format checks, the nine documentation snippets
in the edited pages, and the eight binary-size Python tests pass locally.

## Follow-Up

Benchmark functions live in dedicated source files. Selecting another
native entry in a module with `main` would require a backend change. Manual
timing regions and per-iteration setup are outside the CLI contract.

## Fixture Isolation, 3 December 2026

Parallel benchmark tests selected the same temporary directory on a macOS
runner after reading the same clock tick. The fixture now includes a per-process
sequence in each directory name. A regression test creates two live directories
with the same timestamp.

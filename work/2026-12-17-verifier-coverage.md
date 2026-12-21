# Verifier Coverage

## Goal

Check protected payloads, rounded float ranges and tensor metadata.
The starting revision is `f931c6fd7db444ad5b09c62fc466c4499b2ffe69`.
[Checkpoint 86](../architecture_docs/86-verifier-coverage-phase6-design-checkpoint.md)
records the proof boundaries.

## Tests

The differential sample test first failed for all three missing programs.
The pull request sample includes the runnable fixtures for shared state,
float ranges and tensor metadata. The suite compares standard output, exit
status and traps between the two native builds and the MIR interpreter.
The compiler tests check positive and negative proof results separately.

## Setup

The original npm lockfile failed the dependency audit for Vite 7.3.7.
The 7.3.8 patch keeps the existing package constraints. The npm and Cargo
audits pass, with allowed warnings about yanked dependencies.

## Baseline

Before the changes, the CLI reports AU5101 for the protected field,
AU2048 for a floating-point classifier in a contract and AU2002 for
the tensor dtype query. The lock test also exposed a projected write
through a loan that left the verifier with a stale field value.
The recovery fixture exercises the guards for unproved publications.

## Combined Checks

All 1,268 documentation examples and 27 differential harness tests passed.
The combined compiler passes formatting and Clippy. The runtime suite
passed with one test thread and a memory-backed temporary directory.
The three positive fixtures matched across native builds and MIR, with
26 checks removed. The recovery example kept its runtime guards.

The full sample passed all 29 programs with 149 checks removed.
All seven new programs agreed across both native builds and MIR.
The default compiler library run timed out during object emission in
the maintained examples test. The instrumented run and the run with
test profile optimization level 1 passed all 3,225 tests. The native
binary size check and its eight Python tests passed on Linux.

Two CLI tests could time out before the first print under load.
Six of twelve concurrent invocations captured output at 100 ms and
all twelve did at one second. The tests use a two-second deadline and
keep their output and failure assertions. CLI defaults are unchanged.

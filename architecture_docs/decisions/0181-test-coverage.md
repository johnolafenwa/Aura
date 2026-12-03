# ADR-0181 Test Coverage Reports

Proposed 2026-12-02. [Design checkpoint](../51-test-coverage-design-checkpoint.md)

## Decision

Collect coverage only when `aura test` receives `--coverage`. Count executed
source lines and control-flow outcomes in the package's loaded modules. Report
per-file totals as part of the test report. Write a self-contained HTML report
and offer LCOV for other tools. Keep probes out of ordinary execution and keep
probe data separate from the program's output and metrics.

## Scope

Coverage runs on the MIR interpreter. Native test entry selection and counter
transport require separate compiler and runtime work. Tests that never run
because they were filtered out contribute no hits. Compile-time evaluated code
and source files absent from a run's module graph contribute no coverage sites.

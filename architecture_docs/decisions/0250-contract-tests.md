# ADR-0250: Run Generated Calls Through the Test Runner

Status: Proposed

Date: 2026-12-13

## Context

A trusted body can break a promise the verifier assumes. A runtime
check can also fail on an input nobody has tried.

## Decision

`aura test --contracts` checks the source at its package level and
then executes generated calls. It starts with trusted and runtime-checked
functions. A seed and a case count make the search repeatable. A time
limit bounds each test and solver query. Reports show the input of the
first failure in each function. A candidate outside the target's domain
does not count as a test. A nested contract failure counts.

## Consequences

Tests can expose a fault but cannot prove a contract. Every call runs
the actual body, including side effects. Only run the command on code
safe to execute repeatedly. Keep stubs and unsupported signatures visible
as skips in both report formats.

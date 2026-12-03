# ADR-0245: Mutate code to test a specification

Status: Accepted.

## Context

A proved contract may permit implementations that return the wrong
answer. The verifier checks the stated obligations. It cannot infer the
intended behaviors absent from the contract.

## Decision

Generate independent source edits in contracted function bodies.
Use the public verifier with its cache disabled. Report a change that
still proves as a survivor and measure the fraction of scored changes
that the verifier kills. Exclude targets with an unproved original and
record their mutants as undecided. Optionally run package tests on
survivors to observe which changes those tests catch.

## Consequences

The score depends on the operators, sample, target functions, and solver
limits. A survivor is evidence to inspect, since an edit may be
behaviorally equivalent. The test result does not alter the verifier's
score.

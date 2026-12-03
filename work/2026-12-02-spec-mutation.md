# Spec Mutation Testing

The command measures how often a function's verifier obligations reject
representative body edits. It reports surviving edits with the original
postconditions and can run package tests on those survivors.

The dated mutation baseline records coverage of examples, standard library
source, and run-pass fixtures. Protected compiler sources and contracts
remain with their owners. Checkpoint 78 records public API gaps.

## Verification

All 28 mutation crate tests and five CLI mutation tests passed locally.
The tests cover CRLF edits, deterministic sampling, package test outcomes
and workspace lockfiles. The parallel package check gives each verifier
worker its own lockfile. The proof-status compiler check covers trusted
bodies, stubs, and exact function names with zero obligations.

The native binary check passed. The integration base and mutation branch
both produced a 1,211,352-byte hello-world binary on Linux x86-64.

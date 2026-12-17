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

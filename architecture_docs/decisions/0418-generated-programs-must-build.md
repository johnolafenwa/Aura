# ADR-0418: Programs the checker accepts are built from random seeds

Status: Accepted.

## Context

The checker, the lowering and the MIR validators each hold their own rules
about loans. A program that passes one and fails another is a bug, and it was
found only when someone happened to write that program.

## Decision

`scripts/generated_programs.py` writes random functions that lend, match, loop
and leave early over one small set of classes. It drops the functions
`aura check` refuses, builds the rest with `aura build --dev`, and compares
what the binary prints with `aura run`. A seed names a program, so a failure
repeats, and each failing function is written to a file on its own.

CI builds six fixed seeds, 180 functions, in well under a minute. Work on
loans, matches or lowering should try new seeds locally.

## Alternatives

- **New seeds on every CI run.** They find more, but fail pull requests that
  did not cause the failure.
- **Fuzzing from bytes.** The fuzz targets in `fuzz/` do that. Almost nothing
  they produce passes the checker.
- **One shared implementation of the loan rules.** It would remove the class
  of bug, and is a far larger change.

## Consequences

The generator covers what it can write: no closures, generics, traits, tasks
or slices yet. Each is a new entry in its tables.

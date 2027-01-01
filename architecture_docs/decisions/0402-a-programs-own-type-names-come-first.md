# ADR-0402: A program's own type names come first

Status: Accepted.

## Context

Built-in modules declare classes with common names, such as `Node`, `File`,
`Rng` and `Stream`. A program that declared an enum of the same name failed
to build with AU2999, or had its match reported as incomplete. A class of the
same name already worked.

## Decision

When a module declares a class or an enum of a name, that name means the
declared type in the module, in the checker and in MIR.

## Consequences

No program that built before changes its meaning.

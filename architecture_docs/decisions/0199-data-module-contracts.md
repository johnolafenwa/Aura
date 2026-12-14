# ADR-0199: Contracts for File and Data Modules

Status: Accepted.

## Context

A caller needs to know how many samples an image holds, where a column
index can point and which read limits an archive accepts. The compiler
can use a library clause even when the function calls a host operation.

## Decision

State bounds at the public Aura function and check host facts in the
matching declaration under `std/contracts`. Use the range of the time
zone library's offset type, including offsets with seconds. State an
optional column index against the list searched by the lookup.

Keep recoverable failures in their existing types. For example, a
negative truncate size returns an I/O error. Restrict an archive read
limit only for an open handle, so a closed stream still reports `Closed`.

## Consequences

Library preconditions reach the verifier and a broken clause reports
AU4009. Avoid per-sample host wrappers. Leave facts about an `Ok` value
unstated where they would require matching a `Result` inside a clause.

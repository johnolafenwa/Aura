# ADR-0280 WASI Command Runtime

Accepted on 2026-12-17. Builds on [ADR-0278](0278-webassembly-targets.md)
and [checkpoint 89](../89-webassembly-target-design-checkpoint.md).

## Context

Wasmtime supplies a WebAssembly System Interface (WASI) Preview 1 command
environment. The native runtime assumes access to thread stacks and a task
scheduler. Silently serializing tasks would change progress guarantees,
including the behavior of a task waiting for a peer.

## Decision

Use a parameterless `main` returning `None` or an `int32` exit code. Reject
top-level executable statements. A normal `None` return exits successfully.

Reuse freestanding text, list and dictionary operations with the
WebAssembly runtime's heap. Keep failed checks as WebAssembly traps.
Compile `print` of text and scalars to standard output. Expose
`fs.exists`, `sys.env`, `sys.unix_time_ms` and `sys.monotonic_time_ms`
through WASI. The host controls which directories and variables the
command can see.

Reject unsupported host calls and imports before linking. Leave task
scheduling, threads and closures outside this profile. These exclusions
keep native process and worker dependencies out of a standalone module.

## Consequences

An application that needs a native host service must move that operation
out of the command or build for a native target. Linking selects the
runtime routines the module uses, so file size depends on the program.

`scripts/check-webassembly.mjs` compares existing run-pass fixtures and
`examples/webassembly/hello.au` on the native host and Wasmtime.

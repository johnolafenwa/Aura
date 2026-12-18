# WebAssembly Commands And Libraries

## Goal

Build a command for Wasmtime and a library for an embedding host. Start
from `origin/main` at `f931c6fd7db444ad5b09c62fc466c4499b2ffe69`.
[Checkpoint 89](../architecture_docs/89-webassembly-target-design-checkpoint.md)
and [ADR-0278](../architecture_docs/decisions/0278-webassembly-targets.md)
describe the target choices. See [ADR-0279](../architecture_docs/decisions/0279-webassembly-library-abi.md)
for the library interface and [ADR-0280](../architecture_docs/decisions/0280-wasi-command-runtime.md)
for command support.

## Work

- Select WASI Preview 1 or an import-free core module. Reuse the
  freestanding value representation and link a target runtime.
- Exercise the command through Wasmtime and the library through Node.
  The [examples](../examples/webassembly/) cover output, a widening sum and
  a UTF-8 round trip.
- Document setup, runtime limits, host memory ownership and both commands in
  [WebAssembly](../docs/manual/webassembly.md).

## Verification

The unmodified compiler rejected both target names. Both examples pass
`aura check`, `aura fmt --check` and `aura verify`. The verifier proves
all eight checks in the library. The command has no proof obligations.
The documentation site tests, the eight fenced examples on the edited
pages, the identity checks and the VitePress build pass.

Both builds used the default verification level on x86-64 Linux with
LLVM 22.1.2 and Rust 1.95.0. Wasmtime printed `Hello, WebAssembly!` from
the 49,710-byte command. Node ran the manual's JavaScript against the
17,322-byte library and printed `42n` and `café`.

## Follow-Up

The target runtime has no worker threads. Programs using tasks or
capturing closures need a native build. The embedding profile has no
system imports. A component interface would require another host contract.

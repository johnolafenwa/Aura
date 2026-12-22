# ADR-0279 WebAssembly Library Exports

Accepted on 2026-12-17. Builds on [ADR-0278](0278-webassembly-targets.md)
and [checkpoint 89](../89-webassembly-target-design-checkpoint.md).

## Context

A browser can instantiate a core module without system imports. It cannot
pass a JavaScript string directly to a WebAssembly function. Aura text can
contain a zero byte, and a result can share storage with an input.

## Decision

Use the existing `export "C" def` declaration. Give each function its
declared name and a scalar WebAssembly signature. Pass text as a 32-bit
offset into exported linear memory. Reject mutable export parameters.
Reserve `memory`, memory routines and the `aura_` prefix for the runtime.

The host requests a zeroed buffer with `aura_wasm_alloc(n + 1)` and writes
`n` bytes of UTF-8. Keep the final zero byte for C callers. The host must
pass a live offset from this instance and may write only the input payload.
Invalid UTF-8 or a missing terminator traps. A zero allocation result
indicates failure.

The host retains its input reference across a call. A text result carries
one reference for the host. Read its byte length with `aura_wasm_len` and
release each reference once with `aura_wasm_free`, even if two offsets
are equal. This lets a host recover embedded zero bytes without depending
on Aura's internal allocation layout.

## Consequences

Each instance owns its heap. Calls run on the caller's thread. A failed
check traps in the host. There is no native library worker pool or
last-error function. Recreate JavaScript memory views after calls that can
grow linear memory.

`scripts/check-webassembly.mjs` exercises the scalar and text exports in
`examples/webassembly/exports.au` and checks the import list, UTF-8
validation and text lifetime.

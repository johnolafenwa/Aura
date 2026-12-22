# ADR-0278 WebAssembly Targets

## Decision

Select the command profile with `--target wasm32-wasip1`. Wasmtime runs
Preview 1 core modules directly and Rust distributes its runtime libraries
for this target. Preview 2 components would require an adapter and a second
packaging step.

Use `--target wasm32-unknown-unknown --lib` for a core module with explicit
`export "C" def` entry points. The embedding host supplies no system imports.
Both targets produce a .wasm file by default.

## Consequences

Use one LLVM object format and one linker. Keep the two host interfaces
separate. Neither profile starts worker threads or silently serializes tasks.

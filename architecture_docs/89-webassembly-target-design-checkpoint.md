# WebAssembly Target Design

Use LLVM's WebAssembly object writer and wasm-ld for two core module profiles.
Keep Aura words at 64 bits and convert addresses at the linear memory boundary.
Reuse freestanding lowering for values and checks. Link only the target runtime
functions the program uses. Keep proof checking ahead of emission.

| Target | Entry | Host |
| --- | --- | --- |
| wasm32-wasip1 | command with main | Wasmtime, Preview 1 imports |
| wasm32-unknown-unknown | --lib, named C exports and memory | WebAssembly.instantiate without imports |

Test scalar and text calls across the host boundary. Check heap, lists,
dictionaries and traps against the freestanding subset. Measure linked bytes
and compare command output with native builds. Reject unsupported imports,
task scheduling, threads, unsupported closures and incompatible output modes
before linking. Report missing tools and linker failures with actionable errors.
The browser profile has no ambient filesystem, environment or clock.
A component ABI and shared memory need different host contracts and stay out
of these profiles. See ADR-0278.

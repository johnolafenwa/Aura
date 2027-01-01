# Aura Architecture Docs

This folder is a guided architecture map for Aura as it exists in this repository today. It is written for two audiences at once:

- readers who want an accurate explanation of how the current implementation works
- readers who are new to compiler internals and need each stage explained from first principles

The docs are intentionally grounded in the actual source tree. When a chapter says "this is how Aura works", it points at the real implementation files, not an idealized design that only exists in a proposal.

![Aura compiler pipeline](assets/compiler-pipeline.svg)

```mermaid
flowchart LR
    A["Aura source (.au)"] --> B["lexer.rs"]
    B --> C["parser.rs"]
    C --> D["ast.rs"]
    D --> E["sema.rs"]
    E --> F["mir.rs"]
    F --> G["mir_runtime.rs (aura run)"]
    F --> H["native_codegen.rs (aura build)"]
    H --> I["native_runtime.rs"]
    E --> J["analysis.rs (aura analyze / complete)"]
    J --> K["aura-language-server"]
    K --> L["vscode-aura"]
```

## Reading order

1. [00-glossary.md](00-glossary.md)
2. [01-system-overview.md](01-system-overview.md)
3. [02-ast-and-source-model.md](02-ast-and-source-model.md)
4. [03-lexer.md](03-lexer.md)
5. [04-parser.md](04-parser.md)
6. [05-semantic-analysis.md](05-semantic-analysis.md)
7. [06-mir.md](06-mir.md)
8. [07-mir-runtime.md](07-mir-runtime.md)
9. [08-native-codegen-and-runtime.md](08-native-codegen-and-runtime.md)
10. [09-packages-and-module-loading.md](09-packages-and-module-loading.md)
11. [10-cli-and-build-tools.md](10-cli-and-build-tools.md)
12. [11-editor-tooling.md](11-editor-tooling.md)
13. [12-testing-and-quality.md](12-testing-and-quality.md)
14. [13-end-to-end-walkthrough.md](13-end-to-end-walkthrough.md)
15. [14-priority-roadmap.md](14-priority-roadmap.md)
16. [15-backend-boundary.md](15-backend-boundary.md)
17. [16-batch-1-design-checkpoint.md](16-batch-1-design-checkpoint.md)

The remaining chapters are design checkpoints and notes. Each records the
decisions taken before a piece of work started, so its status line gives the
date of that decision, not the state of the implementation today.

- [17-batch-2-3-design-checkpoint.md](17-batch-2-3-design-checkpoint.md): collection access, initialization, and resource management
- [18-batch-4-design-checkpoint.md](18-batch-4-design-checkpoint.md): everyday syntax and API usability
- [19-batch-5-design-checkpoint.md](19-batch-5-design-checkpoint.md): lean native binaries
- [20-batch-7a-design-checkpoint.md](20-batch-7a-design-checkpoint.md): runtime value performance
- [21-batch-6-design-checkpoint.md](21-batch-6-design-checkpoint.md): typed agent APIs and serialization
- [22-batch-7-design-checkpoint.md](22-batch-7-design-checkpoint.md): the LLVM backend and native performance
- [23-verification-design-checkpoint.md](23-verification-design-checkpoint.md): contracts and static proof
- [24-typed-layouts-design-note.md](24-typed-layouts-design-note.md): typed native layouts
- [25-batch-9-design-checkpoint.md](25-batch-9-design-checkpoint.md): iterators and generators
- [26-batch-8-design-checkpoint.md](26-batch-8-design-checkpoint.md): the multicore runtime
- [27-trait-objects-design-checkpoint.md](27-trait-objects-design-checkpoint.md): trait objects
- [28-freestanding-design-checkpoint.md](28-freestanding-design-checkpoint.md): freestanding builds
- [29-ffi-v2-graphics-design-checkpoint.md](29-ffi-v2-graphics-design-checkpoint.md): FFI v2 for graphics libraries and the raylib package
- [30-first-class-closures-design-checkpoint.md](30-first-class-closures-design-checkpoint.md): storing closures and closures with statement bodies
- [31-shared-state-design-checkpoint.md](31-shared-state-design-checkpoint.md) covers shared mutexes, atomics, and maps.
- [32-collections-text-numbers-design-checkpoint.md](32-collections-text-numbers-design-checkpoint.md) covers collection types, text operations and numeric types.
- [33-failure-recovery-design-checkpoint.md](33-failure-recovery-design-checkpoint.md): trap recovery and call depth
- [Class items design checkpoint](34-class-items-design-checkpoint.md) covers delegation, property setters, destructor hooks, and method decorators.
- [40-freestanding-heap-design-checkpoint.md](40-freestanding-heap-design-checkpoint.md): allocation in freestanding builds
- [60-function-values-hold-closures-design-checkpoint.md](60-function-values-hold-closures-design-checkpoint.md): plain `def` types that hold closures, typed lambdas, and lambdas with statement bodies
- [70-proof-driven-design-checkpoint.md](70-proof-driven-design-checkpoint.md): Aura as a proof-driven language, its vocabulary, principles and roadmap
- [75-mapped-file-views-design-checkpoint.md](75-mapped-file-views-design-checkpoint.md): zero-copy `Span[uint8]` views of memory-mapped files
- [93-strict-default-design-checkpoint.md](93-strict-default-design-checkpoint.md): `strict` verification as the level of a new package
- [95-derives-design-checkpoint.md](95-derives-design-checkpoint.md): derived `Eq`, `Hash`, `Ord`, `Display`, and generic `json.Codec`
- [96-lint-and-repl-design-checkpoint.md](96-lint-and-repl-design-checkpoint.md): `aura lint` rules and settings, and the replaying `aura repl`
- [97-proved-check-removal-default-design-checkpoint.md](97-proved-check-removal-default-design-checkpoint.md): release builds leave out proved checks by default
- [105-proved-decompressor-design-checkpoint.md](105-proved-decompressor-design-checkpoint.md): a gzip and zip decompressor proved safe on every input
<<<<<<< ours
- [113-float32-products-design-checkpoint.md](113-float32-products-design-checkpoint.md): kernels and threads of `float32` matrix products
=======
- [108-proved-conditions-design-checkpoint.md](108-proved-conditions-design-checkpoint.md): release builds leave out the conditions of proved checks, and entry checks every caller proves
>>>>>>> theirs
- [119-nested-objects-design-checkpoint.md](119-nested-objects-design-checkpoint.md): how generated code uses an object that another object or a list holds, without a copy
- [120-values-in-boxes-design-checkpoint.md](120-values-in-boxes-design-checkpoint.md): how generated code uses what an enum, a union or a class holds, without a copy
- [124-float-maths-and-wide-integers-checkpoint.md](124-float-maths-and-wide-integers-checkpoint.md): float maths and 128-bit integers without boxes, constants read once for a loop, and checks proved without unread floats
- [125-tuples-sorting-and-trait-calls-design-checkpoint.md](125-tuples-sorting-and-trait-calls-design-checkpoint.md): which tuples are kept as plain records, and which calls use a list element or a stored function in place

Accepted language and runtime decisions are recorded separately in
[`decisions/`](decisions/README.md). The architecture chapters describe the
current implementation; an accepted decision can therefore precede its
implementation, and its ADR records the completion gate explicitly.

## Source anchors

The main implementation files these docs refer to are:

- [`crates/aura-compiler/src/lib.rs`](../crates/aura-compiler/src/lib.rs)
- [`crates/aura-compiler/src/lexer.rs`](../crates/aura-compiler/src/lexer.rs)
- [`crates/aura-compiler/src/parser.rs`](../crates/aura-compiler/src/parser.rs)
- [`crates/aura-compiler/src/ast.rs`](../crates/aura-compiler/src/ast.rs)
- [`crates/aura-compiler/src/sema.rs`](../crates/aura-compiler/src/sema.rs)
- [`crates/aura-compiler/src/mir.rs`](../crates/aura-compiler/src/mir.rs)
- [`crates/aura-compiler/src/mir_runtime.rs`](../crates/aura-compiler/src/mir_runtime.rs)
- [`crates/aura-runtime/src/runtime_value.rs`](../crates/aura-runtime/src/runtime_value.rs)
- [`crates/aura-compiler/src/native_codegen.rs`](../crates/aura-compiler/src/native_codegen.rs)
- [`crates/aura-runtime/src/native_runtime.rs`](../crates/aura-runtime/src/native_runtime.rs)
- [`crates/aura-compiler/src/package.rs`](../crates/aura-compiler/src/package.rs)
- [`crates/aura-compiler/src/analysis.rs`](../crates/aura-compiler/src/analysis.rs)
- [`crates/aura/src/main.rs`](../crates/aura/src/main.rs)
- [`tools/aura-language-server/src/server.js`](../tools/aura-language-server/src/server.js)
- [`tools/aura-language-server/src/compiler_bridge.js`](../tools/aura-language-server/src/compiler_bridge.js)
- [`tools/vscode-aura/src/extension.js`](../tools/vscode-aura/src/extension.js)

## What Aura is today

Aura is a language implementation monorepo. The current maintained execution architecture is:

- `aura run` parses, checks, lowers to MIR, and executes with the MIR runtime
- `aura build` parses, checks, lowers to MIR, lowers again into native code with LLVM, and links against the direct runtime
- editor tooling prefers compiler-produced analysis and only falls back to local JavaScript analysis when it has to

These docs explain the maintained architecture implemented in this repository.

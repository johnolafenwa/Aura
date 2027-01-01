# Aura Architecture Decision Records

Pre-ADR-0042 documents use the former working name Aurora.

These ADRs record accepted language and runtime decisions, contained
provisional decisions awaiting a named checkpoint, and proposed designs that
are not yet scheduled or ratified. `Accepted` means the design is binding; it
does not by itself claim that the implementation is complete. `Provisional`
and `Proposed` decisions are not binding until ratified. Each ADR names the
test locations that must prove completion.

`Accepted direction; detailed design pending` records user-approved behavior
without treating every retained design detail as ratified. Each such ADR lists
its remaining questions and implementation status. The 2026-09-06
[roadmap decisions](../14-priority-roadmap.md#approved-decisions) are recorded
in ADR-0052 through ADR-0064 where relevant. Existing accepted ADRs retain
their implemented contracts and link to future extensions; future approval
does not change the current Manual or compiler. In particular, the global
`Option[T]` replacement belongs to ADR-0052's later implementation family.

The [Batch 1 detailed design checkpoint](../16-batch-1-design-checkpoint.md)
is **Ratified; phase 1 implementation in progress**. The user accepted all recommended
answers except Q6 B and Q20 B; Q23 A includes a Batch 2 review of app-facing
optional dictionary lookup with element loans. Its recorded answers settle
the union, alias, owned-callable, and Option-removal choices for ADR-0052/0058.
Stage 1 records those answers in the ADRs; phase 1 implementation is in
progress on `codex/batch-1-phase-1`. Option removal remains phase 2.

1. [ADR-0001: Contextual `None` and `Option` equality](0001-contextual-none-and-option-equality.md)
2. [ADR-0002: Integer division and modulo](0002-integer-division-and-modulo.md)
3. [ADR-0003: Default integer type](0003-default-integer-type.md)
4. [ADR-0004: String semantics](0004-string-semantics.md)
5. [ADR-0005: Method receivers](0005-method-receivers.md)
6. [ADR-0006: Parameter and loop ownership defaults](0006-parameter-and-loop-ownership-defaults.md)
7. [ADR-0007: Duration representation](0007-duration-representation.md)
8. [ADR-0008: Task-result ownership](0008-task-result-ownership.md)
9. [ADR-0009: Borrowed-return containment](0009-borrowed-return-containment.md)
10. [ADR-0010: Chained comparisons](0010-chained-comparisons.md)
11. [ADR-0011: Typed errors and assertions](0011-typed-errors-and-assertions.md)
12. [ADR-0012: Boolean-only conditions](0012-boolean-only-conditions.md)
13. [ADR-0013: Callable sequencing and ownership](0013-callable-sequencing-and-ownership.md)
14. [ADR-0014: Map literals and indexing](0014-map-literals-and-indexing.md)
15. [ADR-0015: Explicit and default argument evaluation order](0015-explicit-and-default-argument-order.md)
16. [ADR-0016: Retained non-copy expression borrows](0016-retained-noncopy-expression-borrows.md)
17. [ADR-0017: Iteration source selection](0017-iteration-source-selection.md)
18. [ADR-0018: Fixed resource read limits](0018-fixed-resource-read-limits.md)
19. [ADR-0019: Duration conversion and timer policy](0019-duration-conversion-and-timer-policy.md)
20. [ADR-0020: Randomness algorithm and security boundary](0020-randomness-algorithm-and-security-boundary.md)
21. [ADR-0021: JSON value model and codec policy](0021-json-value-model-and-codec-policy.md)
22. [ADR-0022: Implicit shared, `mut`, and `own` capability syntax](0022-implicit-shared-mut-own-capability-syntax.md) — accepted, ratified, and implemented
23. [ADR-0023: Byte-vector codecs and hashing policy](0023-byte-vector-codecs-and-hashing-policy.md)
24. [ADR-0024: Assertion evaluation and diagnostic policy](0024-assertion-evaluation-and-diagnostic-policy.md)
25. [ADR-0025: Newline continuation and delimited layout](0025-newline-continuation-and-delimited-layout.md)
26. [ADR-0026: Minimal tuples](0026-minimal-tuples.md)
27. [ADR-0027: Conditional expressions](0027-conditional-expressions.md)
28. [ADR-0028: Membership operators and comparison chains](0028-membership-and-comparison-chains.md)
29. [ADR-0029: `enumerate` and `zip` loop forms](0029-enumerate-and-zip-loop-forms.md)
30. [ADR-0030: `len` and `str` builtins](0030-len-and-str-builtins.md)
31. [ADR-0031: CLI backend defaults](0031-cli-backend-defaults.md)
32. [ADR-0032: Guarded lightweight-task stacks](0032-guarded-lightweight-task-stacks.md) — Accepted at the Batch 4 checkpoint
33. [ADR-0033: Structural Transfer and task-result consumption](0033-structural-transfer-and-task-results.md) — Accepted at the Batch 4 checkpoint
34. [ADR-0034: Typed heterogeneous `select`](0034-typed-heterogeneous-select.md) — Accepted after the Batch 5 nested-payload closure
35. [ADR-0035: Configurable blocking-I/O pool](0035-configurable-blocking-io-pool.md) — Accepted after the Batch 5 default-parallel watchdog closure
36. [ADR-0036: Native structured runtime frames](0036-native-structured-runtime-frames.md) — Accepted at the Batch 4 checkpoint
37. [ADR-0037: Expression closures and value capture](0037-expression-closures-and-value-capture.md) — Accepted at the Batch 6 opening checkpoint
38. [ADR-0038: Place-based loans and views](0038-place-based-loans-and-views.md) — Implemented for Aura 0.3
39. [ADR-0039: Comprehensions](0039-comprehensions.md) — Accepted for Aura 0.2 in Batch 6, Phase 7.1
40. [ADR-0040: Owned Vec and String slices](0040-owned-vec-and-string-slices.md) — Accepted for Aura 0.2 in Batch 6, Phase 7.2
41. [ADR-0041: Contiguous numeric arrays and explicit integer arithmetic modes](0041-contiguous-numeric-arrays.md) — Accepted for Aura 0.2 in Batch 6, Phase 7.3
42. [ADR-0042: Aura product identity](0042-aura-product-identity.md) — Accepted before the first v0.2.0 preview publication
43. [ADR-0043: Unified `int64` index domain](0043-int64-index-domain.md) — Accepted for Aura 0.3 in Batch S1
44. [ADR-0044: Canonical collection surface](0044-canonical-collection-surface.md) — Accepted for Aura 0.3 in Batch S1
45. [ADR-0045: Testing framework and assertion introspection](0045-testing-framework-and-assertion-introspection.md) — Accepted for Aura 0.3 at the Batch S1 checkpoint
46. [ADR-0046: String literal forms and f-string format specifications](0046-string-literals-and-format-specifications.md) — Accepted for Aura 0.3 in Batch S1
47. [ADR-0047: Integer literal bases, bitwise operators, and shifts](0047-integer-literals-bitwise-and-shifts.md) — Accepted for Aura 0.3 in Batch S1
48. [ADR-0048: Power, rounding, divmod, and the math module](0048-power-round-divmod-and-math.md) — Accepted for Aura 0.3 in Batch S1
49. [ADR-0049: Match guards and or-patterns](0049-match-guards-and-or-patterns.md) — Accepted for Aura 0.3; class patterns formally deferred to a future dedicated ADR, with approved future direction recorded in ADR-0063
50. [ADR-0050: Module-level constants and deterministic initialization](0050-module-level-constants.md) — Accepted for Aura 0.3 in Batch S1
51. [ADR-0051: Import aliases and keyword-only parameter disposition](0051-import-aliases-and-keyword-only-parameters.md) — Accepted for Aura 0.3; future call metadata in ADR-0058 and import polish in ADR-0063
52. [ADR-0052: Anonymous closed union types](0052-anonymous-closed-union-types.md) — Accepted; detailed design ratified 2026-09-08; implementation in Batch 1
53. [ADR-0053: Function decorators](0053-function-decorators.md) — Accepted; full callable preservation and explicit retry ownership; concrete decorators implemented in Batch 6 step 6
54. [ADR-0054: Generators and the iterator protocol](0054-generators-and-iterator-protocol.md) — Accepted; implemented in Batch 9: `iter.Step`, `Iterator`, `IntoIterator`, associated types, and stackful generators
55. [ADR-0055: Display trait and read-only properties](0055-display-trait-and-properties.md) — Accepted direction; independent delivery and explicit effect boundary; detailed design pending
56. [ADR-0056: Docstrings and documentation metadata](0056-docstrings-and-documentation-metadata.md) — Accepted; implemented in Batch 4 with `aura doc`
57. [ADR-0057: Clean-slate pre-adoption policy](0057-clean-slate-pre-adoption-policy.md) — Accepted as the standing pre-adoption policy
58. [ADR-0058: First-class callables and binding contracts](0058-first-class-callables-and-binding-contracts.md) — Accepted; detailed design ratified 2026-09-08; implementation in Batch 1
59. [ADR-0059: Custom initialization and fallible factories](0059-custom-initialization.md) — Accepted and implemented; `__init__`, definite initialization, and named fallible factories
60. [ADR-0060: Typed context managers and cleanup](0060-typed-context-managers.md) — Accepted and implemented; generic/multiple managers, typed entry/exit, and failure precedence
61. [ADR-0061: Collection-element loans and slice views](0061-collection-element-loans-and-slice-views.md) — Accepted; element and entry loans, `lookup`, and receiver policy implemented (phase 2a complete); slice views pending (phase 2b)
62. [ADR-0062: Typed serialization, validation, and schemas](0062-typed-serialization-validation-and-schemas.md) — Accepted direction; compile-time opt-in and shared metadata; detailed design pending
63. [ADR-0063: Everyday syntax and pattern ergonomics](0063-everyday-syntax-and-pattern-ergonomics.md) — Accepted roadmap direction; syntax/pattern/API details pending
64. [ADR-0064: Native backend strategy and codegen boundary](0064-native-backend-strategy-and-codegen-boundary.md) — Accepted; pre-Batch-1 measurements, incremental thin boundary, and the Batch 7 decision: LLVM replaces Cranelift as the only native backend
65. [ADR-0065: Collection reduction builtins](0065-collection-reduction-builtins.md) — Accepted; `sum`, `any`, `all`, and collection and variadic `min`/`max`
66. [ADR-0066: Sequence builtins, list operators, and slice steps](0066-sequence-builtins-and-list-operators.md) — Accepted; `sorted`, `reversed`, `list`, list `+` and `*`, and `values[start:end:step]`
67. [ADR-0067: Debug builds and the VS Code debugger](0067-debug-builds-and-the-vs-code-debugger.md) — Accepted; `aura build --debug` writes DWARF, and the extension debugs through `lldb-dap`
68. [ADR-0068: Character builtins and string `min`/`max`](0068-character-builtins-and-string-extremes.md) — Accepted; `ord`, `chr`, `str.chars()`, and `min`/`max` of strings
69. [ADR-0069: The builtin prelude](0069-builtin-prelude.md) — Accepted; `Ord`, `Add`, and `From` with builtin implementations, and `Result` methods
70. [ADR-0070: An unused `Result` is an error](0070-unused-results-are-errors.md) — Accepted; `AU2018`, and `_ = expr` discards on purpose
71. [ADR-0071: Task groups live in `with`, and a child failure cancels the group](0071-task-groups-in-with-and-failure-cancellation.md) — Accepted; `AU2019`, and asyncio-style sibling cancellation
72. [ADR-0072: Task placement, stealing, and stack reuse](0072-task-placement-and-stack-reuse.md) — Accepted; local-first spawn, stealing of tasks that have not run, per-worker stack pools
73. [ADR-0073: Streaming file reads, gzip, and HMAC](0073-streaming-reads-gzip-and-hmac.md) — Accepted; `fs.File.read_line`, `read_lines`, and `read_chunk`, the `gzip` module, and `bytes.hmac_sha256`
74. [ADR-0074: FFI links libraries and calls C directly](0074-ffi-library-linking-and-direct-calls.md) — Accepted; `[ffi] libraries`, direct native calls, and the `symbol` clause
75. [ADR-0075: FFI passes C text, out-parameters, and nullable handles](0075-ffi-c-text-and-out-parameters.md) — Accepted; `cstr`, `mut` scalar out-parameters, `Handle | None` parameters, and `mut Handle | None`
76. [ADR-0076: FFI passes a list of scalars as an array pointer](0076-ffi-array-pointers.md) — Accepted; `ptr[T]` and `mut ptr[T]` parameters over the elements of a scalar list
77. [ADR-0077: FFI passes C structs by value and by pointer](0077-ffi-c-structs.md) — Accepted; `extern "C" class` structs in registers or memory by the C calling convention
78. [ADR-0078: Regular expressions](0078-regular-expressions.md) — Accepted; the `regex` module on a linear-time engine, with a `Regex` that holds a pattern number
79. [ADR-0079: Dates and times](0079-dates-and-times.md) — Accepted; `time.DateTime` as an instant with a fixed offset, exact `Duration` arithmetic, RFC 3339 and pattern text
80. [ADR-0080: FFI passes a named function as a C callback](0080-ffi-callbacks.md) — Accepted; function-typed extern parameters over scalars, with a failure parked until the C function returns
81. [ADR-0081: Trait objects are `dyn Trait`](0081-trait-objects.md) — Accepted; `dyn Trait` types, conversion, per-method callability, `match` type arms, `Transfer` supertrait, dispatch on the held type
82. [ADR-0082: The `http` client module](0082-http-client-module.md) — Accepted; a client module written mostly in Aura over a streamed response, with kept connections, redirects, decompression, and server-sent events; replaces `net.http_request_*`
83. [ADR-0083: An opaque handle names the C function that releases it](0083-ffi-handle-drop-functions.md) — Accepted; `drop` clause on `extern "C" opaque class`, run once when the last owner goes away
84. [ADR-0084: Foreign contracts are checked when the program runs, and `aura run` loads libraries privately](0084-foreign-contracts-run-and-libraries-load-privately.md) — Accepted; `AU4009` checks around contracted `extern "C"` calls, kept under `--remove-proved-checks`; `RTLD_LOCAL` loading and host symbols refused
85. [ADR-0085: A program picks its target CPU, and Array kernels pick theirs at run time](0085-target-cpu-and-kernel-dispatch.md) — Accepted; `--target-cpu`, `AURA_TARGET_CPU`, AVX2 copies of the Array kernels chosen at run time, the same results at every width
86. [ADR-0086: Arrays gain `dot`, `matmul`, and reductions in a fixed vectorized order](0086-array-products-and-reordered-reductions.md) — Accepted; `fast_sum` and `fast_mean` over 32 partial sums, checked integer products, strict-order `matmul`
87. [ADR-0087: The `simd` module has lane values written in Aura](0087-simd-lane-values.md) — Accepted; `F64x2`, `F64x4`, `F32x4`, `F32x8` as Copy classes of lanes, lane-by-lane results on both backends, loads and stores lowered to element accesses, counted `range` loops with a literal step
88. [ADR-0088: Array views share storage and copy on write](0088-array-views-share-storage.md) — Accepted; multi-axis and stepped selections, `reshape`, `flatten`, `transpose`, `permute`, slice assignment, reference-counted buffers, value semantics kept
89. [ADR-0089: Arrays broadcast, reduce along an axis, compare, and convert](0089-array-broadcasting-and-elementwise-members.md) — Accepted; broadcasting without promotion, in-place selection updates, axis reductions, elementwise math members, `as Array[T]`, `Array[bool]` masks with comparison members
90. [ADR-0090: `matmul` multiplies stacks of matrices](0090-batched-array-matmul.md) — Accepted; leading dimensions are a broadcast batch, one ADR-0086 product per batch position
91. [ADR-0091: Array elements are reached without a copy](0091-array-zero-copy-transport.md) — Accepted; in-place element reads and writes by coordinates, `Array[T]` extern parameters, `load_array` and `store_array`, shared buffers across tasks
92. [ADR-0092: The `simd` module has `int64` lanes with checked arithmetic](0092-integer-lane-values.md) — Accepted; `I64x2` and `I64x4`, every lane checked and reported as the scalar operation, one joined overflow test for a lane method on AVX2 targets, no `int32` lanes
93. [ADR-0093: A float `matmul` runs in register tiles and on several threads](0093-matmul-tiles-and-threads.md) — Accepted; same bits, `AURA_ARRAY_THREADS`
94. [ADR-0094: A freestanding build writes one object that needs no runtime](0094-freestanding-builds.md) — Accepted; `aura build --freestanding`, `export "C" def`, the `aura_trap` hook, three targets, `AU2052`
95. [ADR-0095: The `mem` module reads and writes raw addresses](0095-mem-module.md) — Accepted; plain, volatile, and atomic access to unsigned integers at a `uint64` address, gated by `allow_ffi`
97. [ADR-0097: The `tensor` module computes on a device, and a GPU runs an expression as one plan](0097-tensor-module-and-devices.md) — Accepted; `Tensor[T]` with a run-time device, Array kernels define every operation, waiting nodes and cached plans on a GPU, Metal buffers Aura owns, CUDA plans compiled to fused kernels by NVRTC
98. [ADR-0098: Tensor gradients are built from tensor operations, and a parameter is the one tensor that changes](0098-tensor-gradients-and-variables.md) — Accepted; indexed operations as index maps, random numbers from a seed and an index, gradients as expressions, `Variable[T]`, plans with several outputs, safetensors files
99. [ADR-0099: The compiler writes `collect` for a bodyless `impl tensor.Module`](0099-derived-tensor-module.md) — Accepted; fields that are parameters, modules and lists of modules; weights in other shapes are an error
100. [ADR-0100: Convolution from indexed reads and a product, and buffers and modes of a module](0100-tensor-convolution-buffers-and-modes.md) — Accepted; `conv2d` and pooling are Aura source over `index_select`, `matmul` and reductions; a `Collector` gathers buffers and mode flags; `Module.train()` and `eval()`
101. [ADR-0101: `aura build --target` builds programs for other Linux machines](0101-linux-targets-for-aura-build.md) — Accepted; x86-64 and arm64, glibc and static musl, from a Linux host; a musl program links the C library the runtime ships; each target has its own runtime library
102. [ADR-0102. Shared state handles](0102-shared-state-handles.md) records how tasks share mutexes, atomics, and maps.
103. [ADR-0103. Lock lowering and native storage](0103-lock-lowering-and-native-storage.md) records how tasks acquire, release, and poison cells.
104. [ADR-0104. Trap recovery with control.recover](0104-trap-recovery-with-control-recover.md) defines the recovery boundary and its result.
105. [ADR-0105. Call depth is bounded by the stack](0105-call-depth-is-bounded-by-the-stack.md) specifies when a recursive call traps.
106. [ADR-0106: C array fields, pointers to struct arrays, and structs on the stack](0106-c-array-fields-and-struct-arrays.md) — Accepted; `array[T, N]` fields of an `extern "C"` class are lists of exactly `N`, `ptr[Name]` passes a list of structs as a C array, one runtime routine converts values to C bytes for both backends, and a struct that does not fit the registers goes to the stack whole on AArch64
107. [ADR-0107: C unions](0107-c-unions.md) — Accepted; `extern "C" union Name:` is a class that holds the union's bytes, with a read-only property and a `from_` function for each member, built by the parser from ordinary declarations and one operation that reads the bytes of one C type as another
108. [ADR-0108. C text in callbacks](0108-c-text-in-callbacks.md) records how a callback receives a copy of NUL-terminated UTF-8 text.
110. [ADR-0110: `math` gains inverse and hyperbolic functions, and exact integer functions](0110-math-inverse-hyperbolic-and-integer-functions.md) — Accepted; 27 functions and `tau`; NaN passes through, a domain error is `AU4001`, overflow is `AU4002`
111. [ADR-0111: Byte-string literals, integer indexing of `str`, and text encodings](0111-byte-strings-str-indexing-and-text-encodings.md) — Accepted; `b"..."` is a `list[uint8]`; `text[i]` is a one-character `str`; `bytes.encode` and `bytes.decode` for eleven encodings
112. [ADR-0112: Set algebra as methods and operators of `set[T]`](0112-set-algebra.md) — Accepted; `union`, `intersection`, `difference`, `symmetric_difference`, three relations, `update`, and `|`, `&`, `-`, `^`
113. [ADR-0113, exact integers, decimals and complex numbers](0113-numbers-module.md)
114. [ADR-0114: The `image` module](0114-image-module.md) — Accepted; PNG, JPEG and Netpbm into a class of three integers and a `list[uint8]`; codecs in the runtime behind nine host functions; a pixel limit checked before decoding; `Array` forms as the bridge to tensors
115. [ADR-0115: A callable value packs where owned callable storage is expected](0115-callable-values-pack-at-typed-destinations.md) — Accepted; a lambda, function, bound method or closure packs at every typed `Callable[...]` destination under the constructor's rules; a lambda captures a Copy parameter by value
116. [ADR-0116: Local Function Bodies And Recursion](0116-local-function-bodies-and-recursion.md) — Accepted
117. [ADR-0117 Ordered collections](0117-ordered-collections.md) covers deques, binary heaps and B-tree maps and sets.
128. [ADR-0128: Freestanding programs allocate through hooks, with an allocator written in Aura](0128-freestanding-allocation-hooks.md) — Accepted; `aura_alloc`, `aura_free`, and `aura_realloc` with sized frees; `mem.alloc`, `mem.free`, `mem.realloc`; a default allocator in Aura source that the build compiles into the object as weak symbols
129. [ADR-0129: A freestanding build keeps tuples and enums of words in machine words](0129-freestanding-plain-values.md) — Accepted; a MIR pass in `prepare` rewrites plain tuples, enums, and `Result` to classes of words; `match` becomes tag comparisons; no heap
130. [ADR-0130 Delegate a trait to a field](0130-delegated-trait-implementations.md)
131. [ADR-0131 A property setter is a mutable method](0131-property-setters.md)
132. [ADR-0132 An owner runs its class drop hook](0132-class-drop-hooks.md)
133. [ADR-0133 Method decorators](0133-method-decorators.md)
135. [ADR-0135 Target Configuration](0135-build-configuration.md)
136. [ADR-0136 Constant Evaluation](0136-constant-evaluation.md)
137. [ADR-0137 Frozen Module Data](0137-frozen-module-data.md)
138. [ADR-0138 Conditional Suites](0138-conditional-suites.md)
139. [ADR-0139 Tooling For Conditional Programs](0139-conditional-tooling.md)
140. [ADR-0140 Mutable module storage](0140-mutable-module-storage.md)
141. [ADR-0141 Fixed-size arrays](0141-fixed-size-arrays.md)
142. [ADR-0142 Typed raw pointers](0142-typed-raw-pointers.md)
143. [ADR-0143 C record layout controls](0143-c-record-layout-controls.md)
144. [ADR-0144 Fixed-width bit operations and atomics](0144-fixed-width-bit-operations-and-atomics.md)
145. [ADR-0145: Freestanding Assembly](0145-freestanding-assembly.md)
146. [ADR-0146 Machine Entries And Object Placement](0146-machine-function-attributes.md)
147. [ADR-0147. Privileged hardware operations in mem](0147-privileged-hardware-operations.md)
148. [ADR-0148: x86-64 Kernel Code Generation](0148-x86-64-kernel-profile.md)
149. [ADR-0149 PC Interrupts Under QEMU](0149-qemu-x86-64-interrupt-board.md)
150. [ADR-0150: A check that reads an unmodeled result is not a failure](0150-unmodeled-results-are-not-failures.md) — Accepted; made-up results are recorded and a refuted check that reads one is reported as not modeled, with no counterexample
151. [ADR-0151: A contract that can never hold is reported](0151-contracts-that-cannot-hold.md) — Accepted; one satisfiability query for the entry assumptions, `AU5120`
160. [ADR-0160: A freestanding build keeps a type inside itself in counted heap blocks](0160-freestanding-boxes.md) — Accepted; `str` in the same blocks with a text library in Aura; an `indirect` payload of an enum's own type is the address of a block with a reference count; block functions in Aura over `mem.alloc`; the MIR pass counts references where the ownership pass stated them
200. [ADR-0200: A `def` value holds a Shared closure](0200-function-values-hold-shared-closures.md) — Accepted; copies share the environment by an atomic reference count; captures own their values, are Transfer and hold no shared mutable handle, so no cycle can form
201. [ADR-0201: Typed lambdas and lambdas with statement bodies](0201-typed-lambdas-and-statement-bodies.md) — Accepted; `lambda (value: T) -> R: ...`, and an indented body when the `:` ends the line, inside brackets too
202. [ADR-0202: Contracts for the core library modules](0202-core-library-contracts.md) — Accepted; `time` host contracts and `DateTime` invariants, `random.Rng` members modeled by the verifier, `sync.Map.len`, shapes of tensor `permute`/`slice`/`expand`/`softmax` and Array `permute`/axis reductions, emptiness of tensor `min`/`max`/`mean`
205. [ADR-0205: A hosted program builds as a C library](0205-c-libraries.md) — Accepted; `aura build --lib` writes a shared or static library and a header; each C call runs as a task on workers the library owns; traps become a zero result and `<name>_last_error`
210. [ADR-0210: The verifier models comprehensions, stepped slices, bit operations, and `Array` elements](0210-verifier-comprehensions-slices-bits-arrays.md) — Accepted; one-append loops give each element as a function of the pass, stepped slices by a quantified copy, exact bit-vector `&`/`|`/`^`, list `==` by element, and `Array` records with a row-major items store and checked constructors
220. [ADR-0220: Aura is a proof-driven language](0220-proof-driven-language.md) — Accepted; contract first, then code, checked by the build; a proof is a contract checked automatically, not a proof assistant; the nine charter decisions of checkpoint 70
221. [ADR-0221: Every function has a proof status](0221-function-proof-statuses.md) — Accepted; proved, runtime-checked, trusted or failed per function; `@verified` replaces `--must-verify`; `@trusted("reason")` skips the body and keeps the contract a runtime check; `todo` stub bodies
222. [ADR-0222: Report v2, explained checks, and deterministic solver limits](0222-verify-report-v2-and-deterministic-limits.md) — Accepted; stable check ids, path to a failure, fix categories, JSON schema 2, `aura verify --explain`, Z3 `:rlimit` with fixed seeds, trap coverage invariant test
223. [ADR-0223: Decorated functions keep their contract](0223-decorated-functions-keep-their-contract.md) — Accepted; the decorated name is a trusted wrapper with the declared contract that calls the decorators' result; callers prove `requires` and assume `ensures`; the body is reported as `name (body)`
224. [ADR-0224: Verification runs in every build](0224-verification-in-every-build.md) — Accepted; `aura build`, `run` and `test` verify through the proof cache; `[verify] level = contracts | strict | off` in `Aura.toml`, default `contracts` (written checks only); `--no-verify`; `aura test` skips the test files' own asserts; no solver means engine only with `AU5152`
225. [ADR-0225: The verifier looks for a bundled solver first](0225-bundled-solver-lookup.md) — Accepted; `--solver`, then `AURA_SMT_SOLVER`, then `z3`/`cvc5` in the `solver` folder next to the `aura` executable, then `PATH`
228. [ADR-0228: A built-in proof engine answers checks before the solver](0228-built-in-proof-engine.md) — Accepted; new crate `aura-proof` (congruence closure, simplex with branch and bound, array read-over-write), sound and incomplete, `--engine on|off|check`, cross-checked against Z3 in CI
229. [ADR-0229: Refinement types are contracts written on types](0229-refinement-types.md) — Accepted; `T where condition` on parameters, results, aliases and fields becomes `requires`, `ensures` and `invariant` in the parser, `AU2160`
230. [ADR-0230: Tensor shape types are contracts about `shape()`](0230-tensor-shape-types.md) — Accepted; `Tensor[E, (B, T, C)]` on a parameter or result becomes a `requires` or `ensures` about `shape()` in the parser; axes are sizes, names or `_`; `AU2161`, `AU2162`
231. [ADR-0231: Spec-quality lints](0231-spec-quality-lints.md) — Accepted; missing contract, `ensures` that reads only inputs, `ensures` that holds with the body erased, `requires` no check needs; AU5170 to AU5173; warning or error by level; `@allow("name")`
232. [ADR-0232: Example clauses](0232-example-clauses.md) — Accepted; `example condition` becomes a hidden asserting function; the verifier checks it against the contracts it calls (AU5174) and `aura test` runs it
233. [ADR-0233: `aura spec` checks contracts without bodies](0233-aura-spec.md) — Accepted; entry contracts can hold, examples agree, lints run; bodies may be `todo` stubs
235. [ADR-0235: The verifier models running totals, dict values, `match` in contracts, local function contracts, and closures passed as contracted callables](0235-verifier-totals-dict-values-local-contracts.md) — Accepted; `partial(k)` totals with an exact 16-pass recurrence and literal bounds, dict value stores by key index, `match`/`is_ok` in contracts, local `def` contracts, closures checked once against a callable type's contract
236. [ADR-0236: A generator's `ensures` describes each item it yields](0236-generator-ensures.md) — Accepted; each `yield` checks the clauses on the item, and a loop over a tracked generator assumes them
238. [ADR-0238: Library functions carry contracts](0238-library-contracts.md) — Accepted; Aura-source std functions prove their contracts (`aura verify --std`); host functions get `@trusted` body-less declarations in `std/contracts/`, assumed by the verifier and checked by the runtime wrapper (`AU4009`)
239. [ADR-0239: An unproved library precondition is a runtime check](0239-library-requires-status.md) — Accepted; a library `requires` or `Array`/`tensor` member rule that a call does not prove leaves the caller runtime-checked, not failed; `Obligation::is_written()`
240. [ADR-0240: Zero-copy views of mapped files](0240-zero-copy-mapped-file-views.md) — Accepted; `view part = map[a:b]` over `fs.Mmap`/`fs.MmapMut` is a shared `Span[uint8]` whose hidden base list reads the mapped bytes through external `SharedVec` storage that keeps the mapping alive; no `view mut`
241. [ADR-0241: `assert ... by` hints and `calc` chains](0241-by-hints-and-calc.md) — Accepted; proof-only asserts with scoped hints (`ProofStep::Enter`/`Exit`), `calc` desugars to one proof-only assert per step plus the composed conclusion
242. [ADR-0242: `opaque spec def`, `reveal`, and recursive specs with a measure](0242-opaque-spec-reveal-and-measured-recursion.md) — Accepted; opaque specs are uninterpreted until `reveal`; a `spec def` with a proved `decreases` unfolds by name with no depth limit
243. [ADR-0243: Quantifier triggers](0243-quantifier-triggers.md) — Accepted; `trigger=` third argument becomes an SMT `:pattern`; a call, index or field read naming every bound variable
244. [ADR-0244: The proof stability report](0244-proof-stability-report.md) — Accepted; `aura verify --stability` asks each solver-proved check again with seeds 1-3 and half the limit; `AU5165` warning
278. [ADR-0278 WebAssembly targets](0278-webassembly-targets.md)
279. [ADR-0279 WebAssembly library exports](0279-webassembly-library-abi.md)
280. [ADR-0280 WASI command runtime](0280-wasi-command-runtime.md)
285. [ADR-0285: SIMD integer lane operators in the verifier](0285-simd-integer-lane-operators-in-the-verifier.md) — Accepted; each lane exact, the caller proves every lane stays in `int64`
286. [ADR-0286: Stepped and named range loops and enumerate counts](0286-stepped-and-named-range-loops-and-enumerate-counts.md) — Accepted; stepped counters keep a bound, named `range` arguments in place count, `enumerate` counts after the lookup
293. [ADR-0293: The book and the examples are proved at strict](0293-proof-first-book-and-examples.md) — Accepted; every compiling book block and every `examples/` program passes `aura verify --strict` in the Docs workflow; `verify-fail:AUxxxx` marks a listing that fails on purpose
294. [ADR-0294: New packages are strict](0294-strict-default-for-new-packages.md) — Accepted; `aura new` writes `[verify] level = "strict"`; a manifest with no `[verify]` section and a loose file stay at `contracts`
296. [ADR-0296: Tuples order lexicographically](0296-tuple-ordering.md) — Accepted; `<`, `<=`, `>`, `>=` and sorting for tuples of integers, floats, `str`, `Duration`, or such tuples
297. [ADR-0297: Sorting with a compare function](0297-comparator-sort.md) — Accepted; `compare=` on `list.sort` and `sorted`, a stable merge sort over positions; `AU2230`, `AU2231`
298. [ADR-0298: Lazy iterator adapters and generator expressions](0298-lazy-iterators-and-generator-expressions.md) — Accepted; `Iterator` default adapters and consumers, generator expressions rewritten onto them; `AU2232`
299. [ADR-0299: Run-time format specs and IEEE float division](0299-runtime-format-specs-and-ieee-float-division.md) — Accepted; `{x:>{width}}` through `MirFormatPart::Dynamic`; float `/`, `//`, `%` by zero give inf or NaN; `AU2233`
300. [ADR-0300: Derived `Eq`, `Hash`, and `Ord`](0300-derived-eq-hash-ord.md) — Accepted; prelude `Eq` (default `eq` is `==`, not replaceable, `AU2250`) and `Hash` (deterministic `uint64`); bodyless impls derive field-by-field, generic types get `T: Ord[T]`/`T: Hash` bounds
301. [ADR-0301: Derived `Display`](0301-derived-display.md) — Accepted; `Name(field=value, ...)` in declaration order, `Name.Variant(...)` for enums
302. [ADR-0302: Derived `json.Codec` for generic types](0302-generic-derived-json-codec.md) — Accepted; generic helpers with explicit type arguments; receiverless forwarders resolved per type by MIR specialization; `json.Codec` for scalars and `str`
303. [ADR-0303: `aura lint` reports warnings from checked programs](0303-lint-command.md) — Accepted; rules in `aura_compiler::lint`, codes `AU2271`-`AU2289` plus compiler warnings `AU2200`/`AU2201`/`AU5001` (amended 2026-12-20), `[lint]` levels, `@allow` and `# aura: allow(...)`, confirmed unused imports, `--fix`
304. [ADR-0304: The REPL replays one session program](0304-repl.md) — Accepted; session kept as source, output marker hides replayed output, bare expressions print, `AU1231`
306. [ADR-0306: Release builds remove proved checks](0306-release-builds-remove-proved-checks.md) — Accepted; `aura build` leaves out what it proves, within a bounded solver effort; `--keep-proved-checks` opts out; `--debug`, `--no-verify`, level `off` and `--freestanding` keep every check
310. [ADR-0310: A wait checks its duration, not the constructor](0310-durations-and-waits.md) — Accepted; `Duration` modeled as nanoseconds, exact comparison and arithmetic, waits from 0 to 292 years, `control.retry` arguments
311. [ADR-0311: Built-in checks are not written checks](0311-built-in-checks.md) — Accepted; `AssertKind::Builtin` for `min`/`max` and owned patterns, decorated `requires` runtime-checked, one source position per path
330. [ADR-0330: Development builds keep the objects an edit does not change](0330-development-objects.md) — Accepted; `aura build --dev`, units by symbol hash, keys over a unit's whole module, constants named by content, lines relative to the frame descriptor
331. [ADR-0331: Development builds share a linked runtime and prove in parallel](0331-shared-development-runtime.md) — Accepted; runtime linked once as a shared library in the cache on Linux and macOS, link after the proofs pass, unused entries removed after 30 days
332. [ADR-0332: Importers share a module](0332-importers-share-a-module.md) — Accepted; one namespace for each module, each search visits a module once, a compiled function declares only the functions it calls
340. [ADR-0340: One public page lists what proofs trust](0340-trust-page.md) — Accepted; `docs/manual/trust.md`, its library list generated from `@trusted` markers and checked in CI
342. [ADR-0342: A build removes proved checks in every source module](0342-remove-proved-checks-in-every-module.md) — Accepted; imported source modules, scalar list writes, erased checks with the full limit; the standard library and `@trusted` bodies keep their checks
343. [ADR-0343: The verifier reads module constants and models list building](0343-verifier-list-building-and-constants.md) — Accepted; `extend`, `xs + ys`, `[x] * n`, frozen integer, `bool` and integer-list constants; a hidden constant name is not modeled
370. [ADR-0370: A `float32` `matmul` rounds each step once](0370-fused-float32-matmul.md) — Accepted; fused multiply-add in inner order, same bits on every CPU, `float64` unchanged
371. [ADR-0371: `float32` products run in packed tiles on threads that stay](0371-float32-matmul-kernels-and-threads.md) — Accepted; AVX-512, AVX2, NEON and SSE2 tiles, helper threads kept between products
390. [ADR-0390: Dict entries, viewed rows and cut text are reached without a box](0390-unboxed-dict-entries-and-cut-text.md) — Accepted; scalar tuples held as words, one probe per lookup, viewed rows lent from their list, `str.from_bytes` appended in one call, one-pass `csv.parse`
391. [ADR-0391: Class values and tuple keys in dicts are used in place](0391-class-values-and-tuple-keys-in-dicts.md) — Accepted; dict entries that hold a class lend their block, tuple keys of up to eight words are looked up without a box
392. [ADR-0392: `Lookup` results, queue elements and dict walks stay out of boxes](0392-lookups-and-dict-walks-without-boxes.md) — Accepted; `Lookup` of numbers and records in result slots, `Deque` of them in its lists, tuple keys as words from any place, one SipHash of the words for integer tuples, dict walks that read records from the entry
393. [ADR-0393: Texts grow where they lie, and sets keep holes](0393-texts-grow-where-they-lie.md) — Accepted; `+=` on a `str` in a field, an element or an entry appends in place, set removal leaves holes as dict removal does, reads by position go on from the last one
394. [ADR-0394: Keys of scalars need no box, and an entry is found once](0394-keys-of-scalars-and-held-entries.md) — Accepted; tuple and class keys of numbers hash as words in every form, a test, a read and a store share one probe, an entry edited through a view is held in a local and put back on a failure, `list.count` and `list.index` compare elements where they lie
395. [ADR-0395: Objects in fields are lent where they lie](0395-objects-in-fields-are-lent-where-they-lie.md) — Accepted; a call on an object in a field gets a kept box that names its bytes, generic holders take the object out, `mut` lends beside arguments that hold objects
396. [ADR-0396: Reads and writes inside list elements stay in place](0396-reads-and-writes-inside-list-elements.md) — Accepted; nested element loans that write, `borrow_nested_reads`, `Array` fields, unboxed lists keep their form
397. [ADR-0397: Wrapping and saturating arithmetic in generated code](0397-width-arithmetic-in-generated-code.md) — Accepted; every integer width up to 64 bits
398. [ADR-0398: A loan of a statement ends with its use](0398-loans-of-a-statement-end-with-their-use.md) — Accepted; conditional arms, loop bounds, nested element assignments, literal arithmetic
400. [ADR-0400: Enum and union payloads are used in their boxes](0400-payloads-are-used-in-their-boxes.md) — Accepted; `match mut` arms change the variant's own box, reading calls borrow payloads and union fields where they lie
401. [ADR-0401: Generic, initialized and recursive classes have layouts](0401-every-class-has-a-layout.md) — Accepted; one record per concrete type, self-holding fields in boxes, collections share storage on copy, deep values walked without recursion
402. [ADR-0402: A program's own type names come first](0402-a-programs-own-type-names-come-first.md) — Accepted; an enum called `Node` or `File` no longer meets a built-in module's class
403. [ADR-0403: Optional fields and returned tuples need no boxes of their own](0403-optional-fields-and-returned-tuples-need-no-boxes.md) — Accepted; a `Node | None` field is one pointer, and a returned pair of them is words.
404. [ADR-0404: Generator expressions a builtin reads at once become loops](0404-generators-read-at-once.md) — Accepted; lazy form decides validity, second check with loop forms, per-generator fallback
405. [ADR-0405: Iterator chains and more generators are loops](0405-iterator-chains-and-more-generators-are-loops.md) — Accepted; adapters run inside the loop that reads them, `collect` and `fold` move in front of their statement, frames for tuples, lists and held generators
406. [ADR-0406: `enumerate` and `zip` bind their targets without a tuple](0406-lockstep-loops-bind-targets-directly.md) — Accepted; lengths read once, elements read into their targets or lent, a tuple only for a plain name or a rest part
407. [ADR-0407: Derived codecs read and write a document in one pass](0407-derived-codecs-read-a-document-in-one-pass.md) — Accepted; a shape text checked against the tape, parts in four lists, the field-by-field decoder only for documents that do not fit; encoding writes a tape from the same shape
408. [ADR-0408: Span bounds and positions are worked out in place](0408-span-bounds-are-worked-out-in-place.md) — Accepted; `int64` words tested in generated code, the runtime call only for the diagnostic
409. [ADR-0409: Float maths passes plain words and keeps one math library](0409-float-maths-in-words.md) — Accepted; one runtime entry for each function, the bundled port of musl's library on every platform, inline instructions only where the result is exact
410. [ADR-0410: Hosted programs keep 128-bit integers in two words](0410-hosted-wide-integers.md) — Accepted; the freestanding record reused, boxes only at runtime borders, failures repeated through the boxed operation
411. [ADR-0411: A check is asked only about the floats it reads](0411-checks-without-unread-floats.md) — Accepted; float definitions are lazy facts, both ways of a branch join to the condition before it, unread float branches leave the path of a counterexample
412. [ADR-0412: Tuples of numbers are plain records](0412-tuples-of-numbers-are-records.md) — Accepted; the copy class layout for tuples of numbers, booleans and records of them, everywhere but dict entries
413. [ADR-0413: Sorts, trait calls and stored functions use elements in place](0413-calls-reach-elements-where-they-lie.md) — Accepted; sort callbacks, run-time trait dispatch and `def` fields are called on the box the list or object keeps
414. [ADR-0414: A container's functions keep their contract when it grows](0414-function-contracts-of-grown-containers.md) — Accepted; validation names a container's elements together where two paths name different ones
415. [ADR-0415: Calls on trait objects use the object where its owner keeps it](0415-trait-objects-are-used-where-they-lie.md) — Accepted; fields, lists in fields, dictionaries, `match` by class and delegation; an object of numbers is passed as its words
416. [ADR-0416: A loop that writes elements keeps the lengths of a list and its rows](0416-lengths-kept-by-element-writes.md) — Accepted; `a[i][j] = v` changes one element of one row, a write that replaces or resizes a row keeps nothing about it, `swap` is exact
417. [ADR-0417: What a match arm and a loop hold](0417-what-a-match-and-a-loop-hold.md) — Accepted; `match mut` on an element, union member views, views in loop headers, elements inside elements
418. [ADR-0418: Programs the checker accepts are built from random seeds](0418-generated-programs-must-build.md) — Accepted; `scripts/generated_programs.py`, six fixed seeds in CI
419. [ADR-0419: A loop finds each row of a nested list once](0419-rows-found-once-before-a-loop.md) — Accepted; native code finds rows at indexes that a loop does not change
     before the loop, and runs a copy of the loop on them as flat lists when nothing shares them
420. [ADR-0420: Lane values run as vectors, and their range is checked once](0420-simd-lanes-as-vectors.md) — Accepted; one test per lane load or store, vector instructions for lane methods and for totals a loop carries
425. [ADR-0425: A Deque is two lists](0425-a-deque-is-two-lists.md) — Accepted; no store in the runtime, half of the queue moves in one step, equal queues have equal values wherever the halves meet
426. [ADR-0426: Collections in objects are read and written where they lie](0426-collections-in-objects-are-read-where-they-lie.md) — Accepted; views hold the collection they view, element and entry reads are loans, an Array row write takes no second holder
440. [ADR-0440: A derived order sorts by its fields in one call](0440-derived-orders-sort-by-their-fields.md) — Accepted; the runtime reads each field once and packs the leading ones into a word per element, the merge with `lt` stays for every other order
441. [ADR-0441: A `with` block registers its object without copying it](0441-with-blocks-register-one-value.md) — Accepted; one call per registration, no sinks or refreshes outside the block, methods that only read are called on a field where it lies
442. [ADR-0442: Objects that never leave a function](0442-objects-that-never-leave-a-function.md) — Deferred; a pass that would turn such objects into locals, set aside because few programs would gain
443. [ADR-0443: Numbers in enums, unions and generic classes are kept as words](0443-numbers-in-enums-and-generics-are-words.md) — Accepted; enums and generic instances of numbers are records, union elements are read where the list keeps them, a changed payload is not written back
444. [ADR-0444: Calls known while compiling run by name](0444-calls-known-while-compiling-run-by-name.md) — Accepted; decorated functions, `Array.map`, returned views, one-line methods and loops over a dictionary's list are resolved in MIR

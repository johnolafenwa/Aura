# Aura Language Reference

This Manual is the normative reference for the implemented Aura language and
runtime. It covers the complete syntax, name and type rules, ownership,
execution, module APIs, diagnostics, limits, and tool contracts, in enough
detail to reconstruct the language accurately.

This Manual documents **Aura 0.19.0 (technical preview)**. The release stamp
below records the implementation baseline commit the Manual was rendered from.

<ReleaseStamp />

The stamp uses the first commit source that applies:

- `AURA_DOCS_COMMIT`, set by release builders
- `GITHUB_SHA`, in GitHub builds
- the checkout's committed `HEAD`, in a clean local build

A dirty or Git-free build shows `local-uncommitted-checkout`. It never invents
a commit or writes a self-referential hash into this source page.

[The Aura Programming Language](/book/) teaches Aura one program at a time.
This reference defines the facts that the book and all other teaching
material must preserve.

Start with [Language Specification](/manual/language-specification) for
scope, terminology, authority, and conformance language.
[Status And Compatibility](/manual/status-and-compatibility) summarizes the
maintained surface by area and states how it may change.

## Language Reference

- [Lexical Structure](/manual/lexical-structure): files, physical and logical
  lines, delimiter continuation, indentation, comments, identifiers, keywords,
  literals, f-strings, and duration literals.
- [Complete Grammar](/manual/grammar): the normative Extended Backus-Naur Form
  (EBNF) grammar, precedence, associativity, contextual syntax, layout, and
  unsupported forms.
- [Compile-Time Evaluation And Conditional Compilation](/manual/compile-time) covers constant bindings, target properties and conditional suites.
- [Names And Scopes](/manual/names-and-scopes): modules, imports, visibility,
  bindings, block scope, the no-shadowing rule, and member lookup.
- [Types](/manual/types): primitive types, tuples, `None`, `Duration`, generic
  types, copy and move categories, and type annotations.
- [Static Semantics](/manual/static-semantics): inference, type equality,
  assignment, calls, operators, constructors, matching, traits, resources, and
  entrypoints.
- [Expressions](/manual/expressions): operators, calls, indexing, owned list
  and `str` slicing, member access, literals, conditional expressions,
  membership and comparison chains, `match` expressions, `try`, and f-strings.
- [Statements](/manual/statements): bindings, assignment, control flow, loops,
  iterators and generator functions, imports, `with`, `pass`, assertions, and
  top-level execution.
- [Tuples](/manual/tuples): fixed structural values and types, recursive
  unpacking and patterns, whole-source ownership, constant indexing, and
  recursive equality.
- [Assertions](/manual/assertions): exact boolean conditions, lazy messages,
  `AU4001` failures, cleanup precedence, and backend behavior.
- [Contracts](/manual/contracts): `requires`, `ensures`, loop and class
  invariants, `decreases`, `old`, `forall`, `exists`, `spec def`, and
  `AU4009` failures.
- [Verification](/manual/verification): `aura verify`, which proves with an
  SMT solver, for every input, that contracts hold and that arithmetic,
  indexes, and key lookups cannot fail. It also covers the proof report,
  what the verifier models, and which proved checks `aura build` leaves out.
- [What Proofs Trust](/manual/trust): every part a proof relies on, the known
  gaps, and each trusted function of the standard library.
- [Spec Mutation Testing](/manual/spec-mutation) finds function body edits that still verify.
- [Library Contracts](/manual/library-contracts): the contracts of standard
  library functions, and how to add one.
- [Functions](/manual/functions): signatures, the bare, `own`, and `mut`
  parameter modes, default and named arguments, `main`, owned returns, and
  call binding.
- [Closures](/manual/closures): contextual expression lambdas, by-value
  captures, repeated read-only calls, consuming single-use calls, and
  structural Transfer.
- [Foreign Function Interface (FFI)](/manual/ffi): explicit package
  authorization, bodyless C declarations, fixed-width scalars, pointer-length
  views, C strings, out-parameters, array pointers, C structs, callbacks,
  opaque handles, and the native safety boundary.
- [Classes](/manual/classes): fields, constructors, methods, receivers,
  associated methods, resources, and mutation.
- [Enums And Pattern Matching](/manual/enums-and-match): variants, payloads,
  exhaustiveness, literal patterns, short-form variants, and match value flow.
- [Generics And Traits](/manual/generics-and-traits): type parameters, trait
  declarations, impls, bounds, associated types, `dyn Trait` trait objects,
  dispatch, and current restrictions.
- [Ownership And Borrowing](/manual/ownership-and-borrowing): moves, copies,
  clones, shared borrows, mutable borrows, field moves, and task boundaries.
- [Execution Model](/manual/execution-model): evaluation order, entry
  execution, backends, cleanup, runtime failures, scheduling, cancellation,
  and external effects.

## Runtime And Library Reference

- [Collections](/manual/collections): `list[T]`, `dict[K, V]`, and `set[T]`,
  with literals, eager owned comprehensions and slices, iteration, mutation,
  and eager list algorithms that take callables.
- [Numeric Arrays](/manual/numeric-arrays): row-major `Array[T]`
  with four numeric dtypes, slices and reshapes that share storage, reductions, native
  kernels, and explicit checked, wrapping, and saturating integer arithmetic.
- [SIMD Module](/manual/simd): lane values of two, four, or eight floats, or
  two or four `int64` values, that native code keeps in vector registers, with loads and stores over
  lists and results that are the same on every machine.
- [Tensor Module](/manual/tensors): `Tensor[T]` values that live on a
  device, the CPU, the Metal GPU of a Mac, or an NVIDIA GPU through CUDA on
  Linux, with the `Array` shape rules, one meaning on every device, whole
  expressions run as one piece of GPU work, gradients, layers, and
  optimizers.
- [WebAssembly](/manual/webassembly) covers commands for Wasmtime and
  functions that JavaScript can call.
- [Freestanding Builds](/manual/freestanding): objects with no runtime and
  no operating system, exported C functions, and the trap hook.
- [Memory Module](/manual/mem): plain, volatile, and atomic access to
  integers at a raw address.
- [Numbers Module](/manual/numbers) covers arbitrary-size integers, exact decimal arithmetic, and complex numbers.
- [Math Module](/manual/math): exact binary64 constants and scalar rounding,
  power, exponential, logarithmic, and trigonometric functions, with explicit
  domain and overflow behavior.
- [Bytes, Text Codecs, And SHA-256](/manual/bytes): `list[uint8]`, strict
  UTF-8 conversion, canonical hex and base64, typed data errors, raw
  SHA-256, and HMAC-SHA256.
- [Crypto Module](/manual/crypto) covers hashes, message authentication,
  authenticated encryption, Ed25519 signatures and key derivation.
- [Gzip Module](/manual/gzip): gzip compression and bounded decompression of
  byte lists, with typed errors.
- [Zstandard Module](/manual/zstd) covers byte lists, file streams and
  compressed `.tar.zst` archives.
- [Archive Modules](/manual/archives): streaming `.zip`, `.tar`, and `.tar.gz`
  readers and writers, with path, link, entry-count, and size limits on
  extraction.
- [Image Module](/manual/image): PNG, JPEG, PPM, GIF, WebP, and BMP pictures
  as pixel lists, animated GIF frames, resizing, channel conversion, and
  `Array` forms for tensors.
- [Regex Module](/manual/regex): compiled regular expressions with
  linear-time search, groups, replacement, and splitting.
- [Time Module](/manual/time): the clocks, `DateTime` with fixed offsets,
  Duration arithmetic, RFC 3339, and pattern formatting and parsing.
- [Time Zones Module](/manual/tz): named IANA time zones, daylight saving time
  disambiguation, zone abbreviations, RFC 9557 formatting, and zoned parsing.
- [HTTP Module](/manual/http): the HTTP client, with streamed bodies,
  server-sent events, redirects, kept connections, and decompression.
- [JSON Module](/manual/json): recursive JSON values, typed parse errors,
  exact number classification, deterministic dumping, derived typed codecs
  and schemas, and resource limits.
- [Randomness Module](/manual/randomness): deterministic seeded streams, exact
  sequence compatibility, unbiased ranges, in-place shuffle, and OS-secure
  integers and bytes.
- [Concurrency](/manual/concurrency): `TaskGroup`, `Task[T]`, `Queue[T]`,
  cancellation, `yield_now`, typed heterogeneous `select`, `wait_any`,
  `wait_all`, and scheduler-aware waits.
- [Sync Module](/manual/sync) covers mutexes, atomic counters and flags, and shared maps.
- [I/O Module](/manual/io): standard input and output, and `io.Error`.
- [CSV Module](/manual/csv): record parsing and writing, streaming files,
  and dictionary rows from a header.
- [YAML Module](/manual/yaml) covers core values, document streams, and typed decoding.
- [XML Module](/manual/xml) covers streamed events, namespaces, and tree paths.
- [TOML Module](/manual/toml) covers typed configuration values and date literals.
- [Filesystem Module](/manual/filesystem): one-shot helpers, `fs.File`, line
  and chunk reads, scoped file cleanup, and byte and text limits.
- [Network Module](/manual/network): TCP, UDP, HTTP, WebSocket, Unix sockets,
  TLS, and HTTP client helpers.
- [Sandbox Module](/manual/sandbox): a function or a whole program in a process
  of its own, with limits on memory, time, files and network.
- [Process Module](/manual/process): subprocess spawning, pipes, completed
  processes, process groups, supervisors, and restart policy.
- [Control-Plane Modules](/manual/control-plane): system and path helpers,
  JSON and TOML compatibility APIs, telemetry, and `control.retry`.
- [SQLite Module](/manual/sqlite): bundled SQLite databases, parameterized
  prepared statements, typed row reads, and scoped transactions.
- [Packages](/manual/packages): manifests, package roots, import resolution,
  lockfiles, and editor analysis behavior.
- [CLI And Tooling](/manual/cli-and-tooling): `aura` commands, diagnostics,
  analysis JSON, completions, build modes, debug builds, and builds for
  other Linux targets.
- [Docstrings And API Docs](/manual/docstrings): where a docstring goes,
  how editors and `aura doc` present it, and its size limits.
- [API Index](/manual/api-index): every maintained builtin function, method,
  enum, and module type in one place.
- [Diagnostics](/manual/diagnostics): compile-time and runtime categories,
  source rendering, machine-readable positions, and CLI exit status.
- [Performance](/manual/performance): reproducible measurements, current gaps,
  evidence provenance, and the optimization direction for later releases.
- [Current Limits](/manual/current-limits): intentional current boundaries and
  practical workarounds.
- [Conformance](/manual/conformance): how executable fixtures and tests map to
  the Manual, and the rules for changing the language safely.

## Conventions Used In This Manual

Code blocks marked `aura` contain Aura code and use the documentation's Aura
highlighter. Shell blocks contain repository commands.
[Complete Grammar](/manual/grammar) defines the language grammar itself.

In signatures, `Duration = ...` marks an optional timeout parameter. The
relevant API section documents its default. Timeouts follow these general
rules:

- A blocking API waits when the timeout is omitted.
- A convenience helper ending in `_or_none` or `_or` may use an immediate
  non-blocking check when its API section says so.
- A timeout result is an explicit variant, such as `TimedOut`, `None`, or
  `process.Error.TimedOut`.
- An explicit timeout must be non-negative and fit the host deadline. An
  invalid value returns the documented typed InvalidInput or process error.
  When the API has no typed error carrier, it traps with `AU4001`.

Two words have fixed meanings:

- **Cloned**: a value returned "cloned" is a new owned value for the caller.
- **Moves**: when a method "moves" an argument, the caller cannot use that
  argument after the call unless it is a copy type.

# Current Limits

This page lists what the Aura compiler, runtime, and tools do not implement today, and the fixed limits they enforce. Limits are grouped by area.

## Language

### Source Text And Layout

- Identifiers are ASCII. Unicode is allowed in string contents, not in identifier spelling.
- A physical tab outside a triple-quoted string is rejected. Inside a triple-quoted string it is exact content. Use `\t` in an ordinary string.
- Physical newlines continue a logical line only while `(`, `[`, or `{` remains open. Continuation indentation is visual, and delimiter kinds must match.
- Backslash continuation is not implemented.
- Ordinary, raw, and f-strings are single-line. Triple-quoted ordinary strings may span physical lines.
- A trailing comma needs a closing `)`, `]`, or `}`. Unparenthesized unpack targets, unparenthesized import lists, and lambda parameter lists reject it.
- The parser's nesting, postfix-chain, and binary-chain guards allow 128 operations. Deeper input is rejected with a diagnostic. Each item of a `with` header after the first counts as one level of nesting.
- The type the checker infers for a tuple expression may hold at most 65,536 type nodes. A larger one, such as a tuple of tuples nested many times, is `AU2999`.
- Statement match arms cannot be inline. An expression match arm may put its expression on the same line after `case pattern:` or use an indented expression body.
- A `for` loop binding cannot shadow a name already visible in the same scope.

### Compile-Time Evaluation

- Each initializer has 100,000 MIR steps and 8 MiB of cumulative logical allocation, shared with its callees.
- A conditional declaration needs a boolean made from target properties and marked module constants. All arms must parse.
- `check --all-targets` varies the target and keeps the chosen cfg values and profile. Supply different feature values to check other feature selections.

[Compile-Time Evaluation And Conditional Compilation](/manual/compile-time)

### Numbers And Durations

- Builtin integer types have fixed widths. For arbitrary-size integers use `numbers.BigInt`. [Numbers Module](/manual/numbers)
- Integer operations require explicit width conversion. Rotate operators, literal suffixes, hexadecimal floating literals and a distinct unsigned-right-shift operator are outside the current syntax.
- Power is builtin-only.
- `round` has no digit-count overload.
- Non-numeric casts are not implemented.
- Duration literals have only the integral `ms`, `s`, and `m` suffixes. There is no `ns` suffix, no fractional Duration literal, and no unary `-Duration`. Use the associated constructors and checked Duration arithmetic for signed and sub-millisecond values.

### Types, Classes, And Returns

- Classes compose traits through owned fields. A view cannot supply a delegated implementation.
- A getter without a setter is read-only. A property result cannot provide a mutable place or a view.
- Copy classes cannot define destructor hooks. Moving an owned field out of a class with a hook is rejected.
- Decorated methods require a concrete callable signature. Generic methods, methods of generic classes, and initializers cannot be decorated.

- Direct recursive fields require `indirect`.
- Empty list, dictionary, and set literals need an expected collection type.
- Class field defaults cannot call user-defined functions. Compute the value before construction, or set the field in `__init__`.
- An initializer cannot move a field out of `self`, cannot return a `Result`, and has one signature per class. Use a named factory for fallible or alternate construction.
- An ordinary `-> T` return value is always owned. A Copy result is an ordinary copy. A non-Copy result must be constructed, cloned when clone-safe, moved from owned input, or produced by an owner operation.
- A function may instead declare one `-> view [mut] T from origin` result tied to a receiver or parameter place.
- A union value passed through a generic bound dispatches its trait methods on the active member on both backends, `mut self` methods included, because native code compiles a copy of the generic function for the union type. A call keeps the generic function instead when the module already has 4,096 copies, when a type argument nests deeper than a layout can, or when the copy would merge union members, as `T | int64` does with `T = int64`. Such a call still runs a `mut self` method on the interpreter only. There the direct backend reports `AU4001` because it has no write-back path to the active payload behind an erased place. Narrow the union to its member before such a call.
- A trait object, `dyn Trait`, has no `clone()`, no `==`, and no copy, so it cannot be a dictionary key or a set element, and `value = items[index]` is rejected for a collection of trait objects. Borrow the element with `view`, call a method on it in place, or take it out with `pop` or `remove`.
- A trait object crosses a task boundary only when its trait has `Transfer` as a supertrait, `trait Job: Transfer:`. A trait with associated types cannot be a trait object.
- A `match` on a trait object needs a final `case _:`, because the set of types that implement a trait is open.
- The MIR interpreter allocates a box for each union payload and closure environment. MIR is Aura's mid-level intermediate representation. The direct backend stores unions and callables inline, as [Performance](/manual/performance#representation) describes. Aura makes no foreign-function or application binary interface (ABI) stability claim for these layouts.

### Strings And Bytes

- `str(...)` is not a constructor. Use string literals and string methods.
- Ordinary and triple-quoted strings may use single or double quotes. F-strings use double quotes.
- Raw strings are single-line. Raw triple strings, raw f-strings, and byte-string literals are not implemented.
- A format specification with replacement fields, such as `{x:>{width}}`, formats a number, `str`, or `bool` value only. Its fields take no specification of their own, and a spec that does not suit the value stops the program. Conversion flags, locale formatting, and the `g`, `G`, `n`, `c`, `#`, and `=` forms are not implemented.
- `str` has scalar-count `len()`, UTF-8 `byte_len()`, and owned Unicode-scalar slicing. `text[index]` and `char_at(index)` read one character by scalar position, in constant time for ASCII text and by a scan otherwise. A `str` cannot be changed through an index. `chars()` lists its scalars as one-character strings, and `ord()` and `chr()` convert between a one-character string and its scalar value.
- One concatenated, formatted, or repeated `str` result is limited to 64 MiB. Aura checks each append before it happens and reports `AU4005` without committing an oversized partial result.
- The hash limits below apply to the `bytes` module. [Crypto](/manual/crypto) also provides SHA-224, SHA-384, SHA-512, SHA3-256, SHA3-512, BLAKE3, HMAC, authenticated encryption, Ed25519 and password hashing.
- `list[uint8]` is the bytes type, and a byte string `b"..."` is a literal of it. Text conversion is explicit: UTF-8 through `to_bytes` and `from_bytes`, and UTF-16, UTF-32, Latin-1, ASCII, and Windows-1252 through `bytes.encode` and `bytes.decode`. Other text encodings, lossy decoding with a replacement character, triple-quoted and raw byte strings, URL-safe or unpadded base64, streaming codecs, incremental hashes, and hashes other than SHA-256 and HMAC-SHA256 are not implemented.

### Tuples

- Tuples have fixed structural types, recursive unpack targets and patterns with one optional rest element, copy-only constant indexing, and non-consuming recursive `==` and `!=` for operands of the same static tuple type.
- There is no empty tuple, tuple iteration, tuple method, named unpacking, mutable tuple-target writeback, dynamic or negative tuple indexing, or tuple-to-collection conversion.
- To take ownership of a non-Copy element, unpack the tuple.

### Views

- Views have identity only for these places: local, parameter, and receiver roots; existing views; class-field paths; fixed tuple positions; list elements; and dictionary entries. Field and tuple projections inside an element are included.
- Set elements, arbitrary temporaries, and escaping enum-payload views cannot be loaned. A list range is loaned as a `Span[T]` view.
- `Span[T]` covers `list[T]`, and `Span[uint8]` also covers the bytes of an `fs.Mmap` or `fs.MmapMut`. There are no spans of `str` or `Array`, a view of a mapped file is always shared, and a method cannot return a span of its receiver.
- A call that returns a `Span[T]` must be bound with `view`. A function with a `Span[T]` parameter or result is not a function value, and a lambda cannot capture a span.
- A returned view of a list element or dictionary entry holds the whole collection at the call site. The caller cannot read a different element while it is live.
- Beside a live element view of the same list, `set(index, value)` works only for a Copy element type. For other element types it is refused with `AU3011`, because it would move the old element out through the collection.
- In a top-level script, an immutable binding above the first top-level statement is a module constant and cannot be the source of a view (`AU3004`). Bind it with `mut`, below the first statement, or inside a function.
- View-bearing aggregates, views into module storage, multi-origin results, returned loan closures, and lifetime-parameterized structural callable types are not available.
- Views and loan closures are never Transfer.

### Function Values

- Capture-free named functions are Copy, `Transfer` values. They may be stored, called through `def(T1, mut T2, own T3) -> R` types, and used as task targets. Bare function-type parameters are shared.
- `receiver.method` binds a closure over the receiver with the method's contract. `Class.method` on a non-generic class is a function value.
- A generic method's type arguments come from `method[T]` or an expected contract. An associated method of a generic class still needs a call.
- A stored callable may return a view of one named parameter. A `from self` view result and loan captures cannot be stored.
- Bare callable destinations require identical complete contracts (`AU2015`). A safe restriction needs a thin alias adapter such as `Unary(function)`, or the constructor of a `Callable[...]` or `TaskCallable[...]` alias. The callable member of a union destination such as `(def(value: int64) -> int64) | None` is a bare destination too.
- Callable identities are tracked through at most eight levels of class field nesting. The MIR validator refuses a call through a callable stored deeper than that.

### Lambdas And Closures

- A lambda with untyped parameters requires complete expected parameter types. Write `lambda (value: T) -> R:` otherwise. A zero-parameter lambda may infer `def() -> R` from its expression body.
- A lambda without a capture list captures by value. An explicit exhaustive `[value, mut value, own value]` list creates shared loans, mutable loans, or owned captures.
- Lambdas cannot have defaults or generics. An indented lambda body needs a written result type.
- A mutable-loan closure is repeatable through a mutable place. A consuming closure is single-use.
- A `def(...) -> R` value holds only Shared closures with owned Transfer captures and no shared mutable handle (`Queue`, `Task`, `sync` types, trait objects, owned callables, unresolved type parameters). Mutable and Consuming closures need `Callable[mut ...]` or `Callable[own ...]`.
- Compiler-known repeatable callback sites keep closure metadata. Task start accepts a qualifying closure by move for one call.
- Conditional and `match` expressions merge capturing closures only through an explicit common `def` or `Callable[...]` contract on the destination. Otherwise, invoke the closure within each branch, or use capture-free lambdas or named functions.
- Owned callable storage, `Callable[...]` and `TaskCallable[...]`, holds owned captures only. A callable value packs where the storage type is expected.

### Comprehensions And Slices

- List, set, and dictionary comprehensions are eager and always return fresh owned collections.
- Comprehension clauses use bare-loop iteration only. There is no comprehension `mut` or `own` source form and no early `break` or `continue`.
- Nested clauses are outer-major. A Queue comprehension receives until ordinary Queue iteration ends.
- A generator expression takes one `for` clause, `AU2232` otherwise. A list, set, or span source is copied when the expression is created, and another builtin collection is read into a list then. A bare generator expression must be a call's only argument, `AU2005` otherwise.
- A generator expression lends each item to its expression. Moving a `str` or another non-copy part out of a tuple item, as in `list(s for (n, s) in pairs)`, reports `AU3002`; call `.clone()` on it.
- A generator expression works in function bodies and lambda expression bodies. Elsewhere, such as in a contract or an indented lambda body, it reports `AU2232`.
- List and str slices accept one contiguous half-open range. A value slice returns a fresh owned copy. `view part = values[a:b]` lends a list range as a `Span[T]`.
- Written slice endpoints use `int64`. Negative endpoints normalize once. Invalid or reversed ranges trap with `AU4003`. Endpoints are not clamped.
- str slice endpoints count Unicode scalar values, and str slicing is O(n): it scans the text up to the end endpoint, or the whole text for a negative or omitted end.
- Slice assignment to a list or `str` is a reserved `AU2005` form.
- Arbitrary sliceable types, grapheme slicing and indexing, and Python-style endpoint clamping are not available.
- List slicing requires clone-safe, repeatably observable elements.

### Collections And List Algorithms

- `for value in mut set:` is not supported.
- Callable-powered list algorithms are eager. `map` and `filter` return owned lists, and `filter` requires clone-safe elements.
- Built-in natural sorting covers all integer types, `float32`, `float64`, `Duration`, and `str`. `str` orders by its UTF-8 bytes, with no locale, case folding, or normalization.
- Tuples order only when every element is an integer, float, `str`, `Duration`, or such a tuple. Other multi-part sort keys need a nominal type with an `Ord` implementation or a `compare` function.
- Keyed `sort`, `map`, and `filter` accept only their exact bare or shared callback parameter capabilities. The callback may be a named function, a repeatable closure, or a packed Shared callable value.
- A `compare` function and a `key` function cannot be given to the same sort. The lazy `Iterator` adapters work on iterators; the list `map` and `filter` methods stay eager.
- There is no parallel traversal, mutable standard-library algorithm callback contract, or algorithm callback with mutable or owned element access.

### Static Storage and Fixed Arrays

- Freestanding module cells require a static initializer. Hosted tasks can share an immutable binding to a synchronization handle. Task-local storage declarations are outside this release.
- A fixed array has a positive compile-time length up to 1,048,576. The inline representation must fit in 2,147,483,647 bytes. Array parameters borrow storage for the call.
- `mem.address_of` takes a writable module cell, fixed-array element or addressable C field. The caller controls the lifetime of raw addresses. A bit-field has no independent address.

### Numeric Arrays

- Numeric `Array[T]` is CPU-only and row-major. It is specialized only by `int32`, `int64`, `float32`, `float64`, or `bool`.
- Shape is runtime metadata. Rank is at least one, and zero dimensions are allowed.
- Arrays of one dtype broadcast. There is no mixed promotion, no `==` or ordering operator (comparisons are members that return `Array[bool]`), no math member on `float32`, and no `for` iteration, autograd, accelerator placement, or distributed storage. The [`tensor` module](/manual/tensors) has gradients and GPU devices. A foreign function takes an Array as a pointer for the length of one call and cannot keep it.
- Slices, `reshape`, `transpose`, `permute`, and `clone()` share the source's elements. A write to an Array that shares its elements copies them first.
- Maintained NumPy comparisons record exact post-reboot workloads and provenance.
- Shape elements, coordinates, and element counts use `int64`. Practical Array size is bounded by address space, allocation limits, element size, and available memory.

### SIMD Lane Values

- The `simd` module has float lanes `F64x2`, `F64x4`, `F32x4`, and `F32x8`, and `int64` lanes `I64x2` and `I64x4`. There are no lanes for `int32` or other narrow integers, and no lane comparisons, masks, shuffles, or fused multiply-add.
- `int64` lanes join the overflow checks of an operation into one test only on x86-64 builds for AVX2 (`--target-cpu x86-64-v3`, `x86-64-v4`, or `native`). Other builds, including Apple Silicon, check each lane with its own branch and run close to the speed of a plain loop.
- `load` and `store` take a `list`, and `load_array` and `store_array` take a rank-1 `Array`. None reads a `Span` or `list[uint8]` bytes as floats.
- A load or store checks its range once for a whole counted loop only when the list is a local or a parameter and the arguments are positional. Other calls check each element.
- A loop in a program that starts tasks checks for a yield in each iteration, so lane loops are not unrolled there.
- The interpreter backend computes each lane as a separate float.

### Foreign Functions

- The foreign function interface (FFI) is package-only and requires `[package] allow_ffi = true`. A root package also reports every reachable FFI-enabled dependency under exact `[ffi] dependencies`.
- Libraries are named in the manifest's `[ffi]` table and linked dynamically. There is no static-library or per-declaration library setting.
- Calls run synchronously on the current worker.
- The exception is a [foreign function marked `blocking`](/manual/ffi). On hosted targets, its caller waits while the worker runs other tasks. A blocking declaration cannot take a callback or serve as an implicit `drop` function.
- The ABI accepts fixed-width scalars, pointers to one scalar, pointers to scalar or struct arrays, C structs and unions, temporary text and byte views, same-length mutable byte views, NUL-terminated `cstr` text, and opaque handles. Empty views use `(NULL, 0)`.
- A callback is a named top-level function. Its parameters can be scalars, pointers to one scalar, or NUL-terminated UTF-8 text declared as `cstr`. Declare a handle parameter as `uint64`. The result is a scalar or `None`.
- Variadic functions, returned views and asynchronous foreign calls are unavailable. Raw pointers support element offsets. Named unsigned C bit-fields support checked assignment. A writable C union member overlaps the other members.
- A `cstr` result is copied and never freed. A result the caller must free needs an opaque handle.
- The nullable Aura types that cross are `Handle | None` and `cstr | None`. A C union uses an `extern "C" union` declaration. See [FFI](/manual/ffi).
- A false C signature or a misbehaving native function is outside Aura's safety guarantees and may terminate or corrupt the process.

### C Libraries

- `aura build --lib` builds for the machine it runs on, without `--target` or `--debug`.
- Exported functions take and return scalars, pointers to one scalar, and `str` as C text. Lists, dictionaries, classes and closures do not cross. [C Libraries](/manual/c-libraries)
- Each call runs as a task on the library's worker threads and costs about 3 microseconds more than its work.
- Two static Aura libraries cannot link into one program. Shared libraries can.
- The runtime does not start again after `<name>_shutdown()`.

### Kernel code

Machine assembly, hardware access and machine attributes require a
64-bit freestanding target. The assembly checker validates declared
operands and clobbers. The target assembler checks instruction text.
Proof stops at assembly. The x86-64 kernel profile uses integer registers
for floating-point values and may need software arithmetic helpers at link
time. [Freestanding Builds](/manual/freestanding)

### Tasks

- A mutex can guard any `Transfer` value. Reentering the same mutex traps with `AU4001`. The lock has no timeout, and several locks require a consistent acquisition order across tasks.
- Each shared-map method is a single operation. Use `sync.Mutex[dict[K, V]]` to protect a sequence of reads and writes.

- `TaskGroup.start(...)` and `start_soon(...)` support bare shared and `own` target parameters. `mut` targets are rejected because child tasks cannot write back through the starting call frame.
- Detached lightweight tasks are not a language form. Use `TaskGroup`.

## Runtime

### Runtime Diagnostics

- MIR and native direct-backend traps carry the same typed Aura call frames and task ancestry. Call frames are innermost first, and task ancestry is youngest first. Every frame keeps its own defining or spawning source path.
- Human diagnostics synthesize the compact call-chain, task-entry, and task-ancestry note lines.
- Structured schema-version-1 diagnostics expose `call_frames` and `task_ancestry` arrays instead. They do not duplicate the generated frame prose in `notes`.
- Aura does not expose host Rust or LLVM backtraces, debugger stack reflection, exception catching, or a standalone-binary JSON switch.
- A [debug build](cli-and-tooling.md#debug-builds) does not show unions, callables, or a class with a field of more than one word, and lldb evaluates C expressions rather than Aura ones. A released value reads `<unset>` or null.

### Scheduling

- The interpreter and native backend preempt a task at its next runtime scheduling check after a 5 ms slice. A long loop body, straight-line computation or unmarked foreign call can delay that check. Cancellation requires a separate check.
- An idle worker can schedule a preempted task. Its stack stays on its original operating system thread. Tasks sharing that thread run one at a time.
- `AURA_WORKERS` defaults to host parallelism. Set an integer from 1 through 4096 to override it. Invalid values fail before execution with `AU4006`.
- Execution order and parallel speedup are unspecified. Aura exposes no worker identity, affinity controls or detached tasks. See [Workers And Scheduling](/manual/concurrency#workers-and-scheduling).

#### Aura 0.19 Scheduling

- Aura task code runs on pinned cooperative scheduler workers. The default count is the available parallelism reported by the host. The `AURA_WORKERS=<positive integer>` override selects an explicit count.
- A task keeps the worker that first runs it for its lifetime. Idle workers steal only children that have not started; a started task's coroutine stack never migrates, so a worker that took several long tasks cannot hand one off later.
- A positive `AURA_WORKERS` value may exceed the host's available-core count. Empty, zero, signed, whitespace-padded, nonnumeric, and overflowing values are rejected before execution with `AU4006` and ``invalid AURA_WORKERS value `<raw>`: expected a positive integer``.
- Scheduling is cooperative, not preemptive. The compiler checks every loop backedge and the entry of every function on a call cycle, and eventually yields from a tight loop or deep recursion, but only to runnable work assigned to that task's worker.
- One long loop body or long straight-line computation can still delay siblings pinned to the same worker. The automatic checks do not inspect cancellation.
- Queue and Task handles are the maintained cross-worker communication surface. All other task captures and results must be owned `Transfer` values, which keeps a share-nothing boundary.
- A task's cancellation and diagnostic context stay isolated from work running on other workers.
- Task scheduling, cross-worker completion, and program-output order are unspecified. There is no worker-index or affinity-introspection API.
- Task execution is maintained on the MIR and direct native backends. Work stealing covers only children that have not started. Moving a started task, preemption, and detached tasks are not available.
- Parallel speedup depends on the workload. Automatic parallelism applies only to task execution.
- MIR is the checked development path, not the performance path. In the multicore control benchmark, four MIR tasks took about `2.1x` the wall time of one task. Interpreter work and synchronization raise the per-task cost when several workers run MIR at once. Use the direct native backend for performance measurements.
- The scheduler uses persistent reactor registrations for nonblocking descriptors, a timer heap for deadlines, and direct Queue, task-completion, and blocking-pool notifications. When idle it blocks until an event or deadline. It has no periodic scheduler tick.

### Task Results

- Non-Transfer task captures, task results, and Queue payloads are rejected with `AU3008`.
- Every other non-repeatable transferable task result has one statically enforced observation right. Direct result methods consume it on every outcome, and multi-task waits consume the complete task list.
- A second runtime claim that reaches the atomic containment check traps with `AU4001`. It does not return or clone the stored value.

### Task Stacks

- An ordinary lightweight task requests 768 KiB of writable coroutine stack.
- `TaskGroup.start_with_stack` and `start_soon_with_stack` accept exact `int64` requests from 256 KiB through 64 MiB inclusive.
- Accepted requests are rounded up to the host page size and guard-protected. Smaller and larger requests are rejected, not clamped.
- The stack override API is provisional.
- The program's first task has a 64 MiB stack in a built program and 256 MiB under `aura run`. No count limits nested calls: a call that would not fit on the running stack traps with `AU4005` ([Call Depth](/manual/failure-recovery#call-depth)). `aura run` reaches a much smaller depth than a built program, because one interpreted call costs about 11 KiB of stack.
- On the MIR backend, a call that would leave less than the interpreter's headroom reserve on the task's writable stack traps with `AU4005` first. The reserve is 128 KiB in optimized builds and 224 KiB in debug-assertion builds, measured above the guard page. A built program checks at the entry of every function that can call itself.
- The 256 KiB lower bound is an opt-in minimum for measured shallow tasks, not a generally safe default. The complete compiled Aura HTTP example faulted when 256 KiB was the global default and succeeded with a 512 KiB default.
- An isolated runtime protocol round trip succeeds with 256 KiB callers because it excludes compiled language-execution frames. It proves the service offload boundary, not a 256 KiB whole-program default.

### Task Memory Measurements

These figures come from the clean Mac14,9 measurement at `181204b`.

- 10,000 parked sleepers used 207,798,272 bytes of worst whole-process resident set size (RSS) and 198,787,072 bytes above the same-process pre-spawn baseline. This passes the maintained 512 MiB gate.
- The runtime accepts larger task counts, but 10,000 sleepers is the maintained memory-capacity bound.
- Three repetitions of 100,000 sleepers plus 1,000 timers peaked at 1,170,735,104, 1,921,531,904, and 2,001,305,600 bytes. Two of the three exceed the 1.5 GiB gate.
- On this 16 KiB-page host, one resident page for each of the 101,000 stackful child coroutines alone requires 1,654,784,000 bytes, before task metadata or the root runtime. An earlier passing observation depended on memory compression and reclaim behavior.
- The contractual 10,000-sleeper bound and the timer, idle, starvation, and multicore controls all pass. Standalone timers had a 6 ms worst arm span and 1 ms p99 overshoot. Idle CPU was below 2%. Starvation latency was 14 ms.
- The four-worker control had a `1.039673x` paired median wall-time ratio with `396.73%` median four-task process CPU on the measured Mac14,9 host.

### Protocol-Step And Blocking-I/O Pools

- Deep HTTP, TLS, and maintained Unix WebSocket library frames run on a separate protocol-step pool with two 2 MiB-stack workers and a 64-job queue.
- Each submitted protocol job is a bounded, nonblocking step. It returns owned protocol state before cancellation or reactor waiting resumes.
- The non-Unix WebSocket fallback does not use the protocol-step pool.
- The protocol-step pool is process-global, lazily initialized, shared by all lightweight schedulers, and lives for the whole process. It has no 0.19 runtime shutdown or join API.
- File reads, resolver work, and listener binding run on the generic blocking-I/O pool. TLS asset bytes are read there, and then PEM parsing and rustls construction run on protocol workers.
- The process-wide blocking-I/O pool defaults from host parallelism, with fallback `4` and a derived `2..=8` clamp. `AURA_BLOCKING_WORKERS=<positive integer>` requests that exact count without clamping.
- `AURA_BLOCKING_QUEUE_CAPACITY=<positive integer>` bounds pending accepted jobs only. Running jobs and admission waiters do not consume it. Without it, the queue is unbounded.
- Full-queue admission is FIFO and scheduler-aware.
- The first runtime preflight reads these settings once, without starting workers. They stay fixed for the process lifetime.
- The first submission creates the complete worker set. Production reuses it until process exit and has no Aura shutdown or join surface.
- The queue capacity bounds the accepted pending backlog, not admission waiters. It cannot interrupt a stuck accepted call or guarantee unrelated blocking-I/O progress while every worker is occupied.
- Cancelling filesystem and other blocking-worker I/O cancels Aura's wait, not an accepted operating-system call. Timeout or cancellation before insertion into the pending queue prevents submission.
- After insertion, the host operation runs exactly once. Its external side effects may still complete while its late result is discarded.

### Size Limits

- Filesystem one-shot reads, `fs.File` whole-file reads, and `fs.Mmap` / `fs.MmapMut` slice and whole-mapping reads are capped at 256 MiB. Larger files are read in pieces with `fs.File.read_lines`, `read_line`, and `read_chunk`, or viewed without copying through `view part = map[a:b]` over an `fs.Mmap`. Mutable views of an `fs.MmapMut` are not implemented.
- `fs.watch` buffers 65,536 events by default. Set `capacity` to change the limit. [Rescan on `Overflow`](/manual/filesystem#file-watching) to recover after event loss.
- Process-pipe and captured-output reads are capped at 64 MiB. So are TCP, Unix, and TLS whole and bounded reads.
- TLS certificate, private-key, and CA-file loading uses the same independent 64 MiB ceiling.
- A bounded byte count of zero is invalid.
- UDP receives accept `max_bytes` from 1 through 65,535.
- The HTTP server accepts at most 64 headers and 16 MiB of wire data per request. The 16 MiB covers the start line, headers, transfer framing, trailers, and body. Outbound HTTP writers have no separate size cap. The `http` client reads a response body in pieces without a total cap; its whole-body reads stop at 64 MiB by default and 256 MiB at most.
- WebSocket messages are capped at 64 MiB. Individual frames and write buffers are capped at 16 MiB.
- Byte-codec inputs have no separate byte-count cap. Byte conversions and the hex and padded-base64 codecs check each fresh destination against a fixed 2,147,483,647-byte safety ceiling first.
- Crossing that codec output ceiling, or failing allocation, traps with `AU4005`. The ceiling is independent of the public str and `list` length domains.
- SHA-256 always returns 32 raw bytes.

### CSV

- CSV reads and writes UTF-8, with a limit of 64 MiB per record. `csv.stringify`
  also limits the full output to 64 MiB. Streaming over `fs.File` has no
  separate limit on total file size.
- CSV delimiters and quote bytes must differ and both must be printable ASCII.

### Networking

- TLS handshakes have a 10-second hard cap, even when the caller supplies no shorter timeout.
- A `WebSocketListener` gives each client 10 seconds to finish its handshake. A client whose handshake fails or stalls is dropped, and `accept` waits for the next client.
- An `HttpListener` gives each client 30 seconds to send its request, and `respond_text`/`respond_bytes` 30 seconds to write the response. A client that sends a malformed request gets 400, 413 or 431, and one that asks for a transfer coding other than `chunked` gets 501; either way, and when a client disconnects or runs out of time, `accept` closes that client and waits for the next one. It fails only for its own timeout, cancellation or a listener error. One slow client still delays the clients behind it by up to its 30 seconds.
- `websocket_connect` accepts only `ws://` and `wss://` URLs. Ping and pong frames are answered and skipped by `recv_text` and `recv_bytes`, which return `None` only at a close.
- TLS APIs require PEM certificate and key assets.
<!--
- The `http` client supports HTTP/1.1 over `http://` and validated `https://`, with streamed bodies, redirects, kept connections, gzip and deflate decoding, and a custom CA file. HTTP/2, proxies, cookies, and streamed request bodies are not implemented.
- The high-level dictionary header model cannot preserve repeated equal field names losslessly. When the wire message repeats a header name, conversion may expose duplicate equal dictionary keys. Repeated headers are not a lossless 0.19 contract.
-->
- Direct HTTPS requests negotiate HTTP/2 or HTTP/1.1. Cleartext HTTP/2 needs
  [prior knowledge](/manual/http). Proxy connections use HTTP/1.1.
- The [HTTP listener](/manual/network#http-server) accepts cleartext HTTP/2.
  Use `header_items()` for repeated fields. The dictionary view loses duplicates.
- HTTP/2 allows 32 streams per connection, 64 KiB header lists and 16 KiB
  frames. The listener accepts request bodies up to 16 MiB.
<!--
- The `http` client speaks HTTP/1.1. See the [HTTP client limits](/manual/http#limits).
- The HTTP server exposes headers as a dictionary, which has no lossless representation for repeated fields. The client exposes all response values in wire order through `get_all`.
-->
- `WebSocketListener` has no explicit `close()` method. WebSocket cancellation and error propagation are not fully aligned with TCP and UDP.

### Time

- Duration is a signed i128 nanosecond language value, but host timer ranges are narrower.
- Negative values, out-of-range host conversions, and overflowing deadline calculations are invalid input, not unlimited waits. The exact error classification is fixed by the Duration design record.
- Named IANA time zones live in the separate `tz` module so programs importing only `time` link no zone database. `time.DateTime` stores offsets in whole minutes, so historical sub-minute Local Mean Time offsets are preserved by `offset_seconds()` and `to_iso_string()` while `offset_minutes()` and `datetime()` round down to whole minutes.

### Images

- [Library contracts](/manual/library-contracts) describe the dimensions and sample count of images returned by `Image.new` and `Image.filled`. A contract cannot name the image inside the `Result` returned by `image.decode`.
- The `image` module holds 8-bit samples only. A 16-bit PNG or PPM is narrowed as it is read.
- It reads PNG, JPEG, Netpbm, GIF including animated GIF frames, static lossy VP8 and lossless VP8L WebP, and common uncompressed BMP with 1-, 4-, and 8-bit palettes, 24-bit BGR, and 32-bit BGRX or BGRA. It writes PNG, JPEG, Netpbm, and BMP.
- GIF encoding, WebP encoding, animated WebP decoding, 16-bit, RLE, and OS/2 BMP variants, TIFF, and AVIF are not provided.
- Metadata, including EXIF orientation, GIF loop counts, and colour profiles, is neither returned nor written.
- An image is decoded and encoded whole in memory. `image.decode` refuses more than 268,435,456 pixels, and `image.decode_up_to` accepts a limit up to 536,870,911. `image.decode_gif_frames` caps cumulative decoded pixels across all frames at 268,435,456 and frame counts at 1,024. `image.decode_gif_frames_up_to` accepts up to 65,536 frames.

### JSON

- JSON supports the recursive `json.Value` tree, typed `json.Error` parse failures, and deterministic dumps.
- JSON has a 128-container depth limit and a shared root-inclusive 262,144-value materialization limit. Parse input and dump output have independent 64 MiB caps.
- Exceeding the node limit, or a controlled parse or conversion allocation failure, traps with `AU4005`. It is not a `json.Error` variant.
- Dynamic `json.parse` uses a separate process-global service with two 2 MiB-stack workers and a total in-flight capacity of two.
- The service reserves capacity before the fallible source copy. Lightweight tasks that find it saturated park through the scheduler. Once admitted, a synchronous parse defers cancellation until the codec completes.
- Runtime materialization, JSON-aware clone and render, and dumping use iterative traversals.
- The parse service lives for the whole process and has no 0.19 sizing or shutdown API.
- The bounded `json.is_valid` and `json.parse_string_map` helpers keep their bounded caller-side paths and do not use that service.
<!-- Superseded by the typed TOML API. -->
<!--
- JSON flat-dictionary and TOML helpers are restricted to typed `dict[str, str]`.
-->
- The compatibility string-map helpers use `dict[str, str]`. Typed TOML
  reads and writes nested values up to 80 levels deep.
- YAML bounds alias expansion and rejects recursive aliases and custom tags.
- XML reads UTF-8 XML 1.0 and rejects document type declarations and external
  entities. Tree paths follow direct children by qualified name.
- JSON has no arbitrary-precision number, streaming codec, or schema validation. A list or dictionary type argument has no `json.Codec`, so a derived generic codec such as `Page[list[int64]]` needs a wrapper class for the list.

### Randomness

- `random.Rng` provides one fixed deterministic stream with integer, floating, and mutable-list shuffle operations.
- There is no global generator, state serialization, reseeding, jump or substream operation, distribution library, choice helper, public direct or transitive clone route, secure floating function, or `random.Error`.
- Clone-producing collection operations are rejected with `AU3007` when their produced value contains or may contain an `Rng`.
- An owned generator may move within one owning task, but it is not `Transfer`. It cannot be a task result or Queue payload.
- Queue handle copies stay valid. A Task handle is copyable only for a repeatable result.
- Generic clone-safety requirements are inferred from callable bodies, propagated through generic calls and imports, and checked after specialization. There is no source annotation for them.
- Trait defaults may establish the clone-safety contract, but an explicit implementation may not strengthen it. Recursive nominal inspection stops conservatively when safety cannot be proved.
- `secure_bytes` accepts at most 2,147,483,647 bytes per request. This is a fixed resource and safety ceiling, independent of the public `list` length domain.
- Larger `secure_bytes` counts fail with `AU4005` before allocation or entropy. Within the ceiling, an unsatisfied allocation or OS entropy request also traps with `AU4005`.

### Retry

- `control.retry` is a sequential eager helper for a repeatable `def() -> Result[T, E]` worker.
- The worker may be a capture-free function value, a repeatable capturing closure, or a packed Shared `Callable` or `TaskCallable` value. Mutable and Consuming workers are rejected with `AU2002`.
- Every `Err` is retryable. There is no error classifier, jitter, attempt hook, shared retry budget, or detached or parallel mode.
- Attempt budgets below one and negative or host-unrepresentable backoffs trap before the worker runs.
- Backoff overflow traps, and worker traps propagate. Task cancellation is not converted to the worker's `E`.

### Sandboxes And Budgets

- `sandbox.run` and `aura run --sandbox` work on Linux and macOS. Windows returns `Unsupported`.
- macOS holds the memory limit only in part, so it needs `allow_partial=true`. See [What Each System Enforces](/manual/sandbox#what-each-system-enforces).
- A sandboxed function is a named function with plain data in and out. It cannot listen on the network, start a program or start another sandbox.
- Sandboxes are new. A first security review found problems, which are fixed apart from the limits that the manual lists. Do not rely on one alone against hostile code. See [Limits Of A Sandbox](/manual/sandbox#limits-of-a-sandbox).
- `control.budget` limits the time of a call and nothing else. There is no memory budget for a task, because tasks share one allocator that does not record who allocated what.

### Other Runtime Limits

- Floating-point `/`, `//`, and `%` by zero follow IEEE 754: they give infinity, negative infinity, or NaN. Elementwise `Array` division by zero still stops the program.
- `float32` literals that overflow may become infinity. Prefer `float64` when large literal validation matters.
- A `float32` held in a field or payload whose declared type is a type parameter renders with the digits of its `float64` widening, so `print(Box[float32](item=x))` shows `Box(item=0.10000000149011612)` for `x: float32 = 0.1`. A field or payload declared `float32`, a `float32` printed directly or rendered by `str`, `to_string()`, or an f-string, and one held in a list, set, dict, tuple, or union render the shortest `float32` spelling.
- Metrics are process-global counters within one running program.
- Log and trace APIs emit structured stderr records. They do not include exporters or scoped spans.
- Package support has local path and git dependencies, but no registry publish or install flow.

## Tooling

- `check`, `run` and `build` report up to 50 source errors by default. Set `--max-errors N` to change the limit. An invalid declaration can hide errors that depend on it.
- [Automatic fixes](/manual/diagnostics#automatic-fixes) require a file and a single target. They can edit checked files under the package source root. Without a manifest, they edit only the named file.
- Spec mutation testing selects source edits with known syntax and skips unresolved call signatures. Survivors can be equivalent to the original function.
- `build` requires a host C compiler, or on Windows the Microsoft linker from the Visual Studio C++ build tools. On Windows `run --backend direct` needs that linker too; plain `run` does not. Source-checkout builds may use Cargo to refresh the native runtime. Release archives carry that runtime and do not require Rust or the source checkout.
- Native `run` cache entries larger than 512 MiB are not retained. The just-built program still runs, but a later invocation rebuilds it instead of using the cache.
- [Verification](/manual/verification#what-it-does-not-model) leaves task scheduling, the results of float `//`, `%` and `**`, tensor contents and GPU availability unknown. It can use shared payload invariants, rounded float bounds and tensor metadata.
- The direct backend is the maintained native backend for the implemented language surface.
- `aura build` always emits directly. A file with no entry point fails with `AU2999` instead of producing an executable.
- Editor tooling uses a persistent compiler service. If that process is unavailable, recovery is lexical only, with no semantic diagnostics or member inference.
- `aura verify` on one file proves only the functions that file defines and reads just the contracts of the modules it imports. With no path, a directory, or several files it proves every module of the package; see [Verifying a Package](/manual/verification#verifying-a-package).
- The verifier knows nothing, or only part, about some values: comprehensions with more than one `for`, `sorted` with `key=`, values changed through a `dict` borrow, escaping closures that keep state, `sync` and `Queue` reads, the numbers in tensors, library calls without a [library contract](/manual/library-contracts), and `int128` bit operations. [What It Does Not Model](/manual/verification#what-it-does-not-model) has the full list.
- The formatter reflows bracketed expressions. A statement without brackets can exceed the configured line width.
- `aura test` discovers each parameterless `def test_*()` function as a separate result. A file with no such function still runs as one file-level test.
- Optional `setup()` and `teardown()` run for each selected case. Teardown runs even after a setup or body failure.
- Parameterized registration returns labeled capture-free `def() -> None` values in `list[(str, def() -> None)]`. Registration runs before `-k` filtering.
- Test discovery is based on the name prefix. Test annotations are not implemented.
- `aura bench` needs dedicated benchmark files. It measures whole function calls, including the loop overhead.
- A timed-out `aura test` stops waiting but cannot terminate its worker thread. The timed-out program may continue host side effects until the process exits.
- [Test coverage](/manual/cli-and-tooling#test-coverage) counts interpreted code in loaded modules. Native executables and compile-time evaluation are outside the report.
<!-- Superseded by HTML API documentation.
- One docstring is limited to 65,536 UTF-8 bytes, and one module's public documentation to 4,194,304 bytes. Exceeding either is `AU2042`. Enum variants, `impl` blocks, and local bindings have no documentation. `aura doc` writes Markdown or JSON, not HTML.
-->
- One docstring is limited to 65,536 UTF-8 bytes, and one module's public documentation to 4,194,304 bytes. Exceeding either is `AU2042`. Enum variants, `impl` blocks, and local bindings have no documentation.
- Recursive `aura fmt` and `aura test` traversal follows directory symlinks without cycle detection.

### WebAssembly

[WebAssembly](/manual/webassembly) commands and libraries are single-threaded.
They have no task scheduler or closures. A library has no access
to the host filesystem, environment or clock. Its exports pass scalars by
value and text by offset into linear memory.

### Native Artifact Profile

- The workspace release profile builds the shipped compiler executable with optimization level 3, fat link-time optimization (LTO), one codegen unit, no debug data, and symbol stripping.
- Panic unwinding stays enabled. The runtime archive keeps linkable symbols.
- Built user executables link with `-Wl,-dead_strip` on macOS, `-Wl,--gc-sections` on Linux, or `/OPT:REF` and `/OPT:ICF` on Windows.
- [Symbol removal](/manual/cli-and-tooling) keeps global symbols for foreign calls.
  On Linux, a build without foreign links, foreign calls or assembly drops
  the static symbol table.
<!--
- After linking on macOS or Linux, `strip -S -x` removes debug and local symbols while keeping the globals that process-global FFI needs.
-->
- Source locations, typed Aura call frames, and task ancestry are embedded runtime metadata and stay available. Native symbol and debugger information is reduced, except in a `aura build --debug` build, which keeps it.
- On macOS and Linux the host toolchain must provide `strip` as well as `cc`.
- User executables link `libaura_runtime.a`, or `aura_runtime.lib` on Windows, which contains the runtime and none of the compiler.

## Design Record

- [ADR-0019: Duration conversion and timer policy](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0019-duration-conversion-and-timer-policy.md)
- [ADR-0032: Guarded lightweight-task stacks](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0032-guarded-lightweight-task-stacks.md)
- [ADR-0033: Structural Transfer and task-result consumption](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0033-structural-transfer-and-task-results.md)
- [ADR-0038: Place-based loans and views](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0038-place-based-loans-and-views.md)
- [ADR-0190: SQLite module](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0190-sqlite-module.md)
- [ADR-0191: Pure-Rust streaming `zip` and `tar` archive modules](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0191-archives-zip-and-tar.md)

### SQLite

- The `sqlite` module embeds SQLite statically and does not implement nested savepoints, user-defined SQL functions, collations, virtual tables, loadable extensions, incremental BLOB I/O, or connection pools.
- Foreign key checks follow SQLite's default and require `PRAGMA foreign_keys = ON` per connection.
- Text and blob column reads are capped at Aura's 64 MiB string and byte limits. [SQLite Module](/manual/sqlite)

### Zstandard

- [Zstandard](/manual/zstd) decodes at most 256 MiB by default across all frames. The window limit is 128 MiB. Dictionaries and seekable decoding are unsupported.
- The `.tar.zst` byte limit includes tar headers and padding.

### Archives

- `zip` supports `Method.Stored` and `Method.Deflate` only. Encrypted archives and other compression codecs return `zip.Error.Unsupported`.
- `zip` and `tar` writers target filesystem paths and do not modify existing archives in place.
- `extract_all` defaults to `max_total_bytes = 268435456` (256 MiB), `max_entries = 10000`, `max_entry_bytes = 67108864` (64 MiB), and `allow_symlinks = false`.
- With links enabled, [archive extraction](/manual/archives) follows up to 40 symlinks per path, all created by the same call inside the target directory.
- POSIX ownership, setuid or setgid bits, ACLs, extended attributes, and GNU sparse tar files are not implemented.

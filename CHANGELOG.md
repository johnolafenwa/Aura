# Changelog

All notable user-facing changes are recorded here. Aura follows semantic
versioning for release artifacts while it remains a technical preview; a minor
preview release may still contain source and API incompatibilities called out
in this file.

## Unreleased

- Compiled programs use an object where another object holds it. Calls on an
  object in a field, inserts into a dictionary field, and reads and writes
  such as `contacts[c].points[k].x += 1` no longer copy. Loops over them
  that took quadratic time take linear time. This includes objects of generic
  classes, such as a `Deque` or a `SortedMap` in a field.
- `Deque` is 25 to 70 times faster for numbers, and faster for every other
  type. It keeps its values in two lists. `pop()` on a list in a class field is
  about ten times faster.
- Two `Deque`s are equal, and are the same dictionary key, when they hold the
  same values in the same order. For booleans, objects and other types the
  answer depended on which ends the values were pushed to.
- `aura build` accepts more programs that `aura check` accepted and it
  refused: `try` and early exits inside `match` arms and loops with open
  views, `match mut` on a field of a `mut` parameter or beside other uses of
  its list, calls that lend one element or two parts of one view and read
  another, a match arm that changes the element it read a number from, a tuple,
  list, or object made from an element's result and the list itself, as in
  `(parts[0].copy(), parts)`, `add(parts[1], parts[1].copy())` with a `mut`
  parameter, a view that only leads to another one, a loop over a list whose
  object is also viewed, module
  constants read through an import, and an optional tested twice.
- Optimized builds of functions with three or more nested loops over lists or
  dictionaries take less than half the time.
- `aura check` reports the programs of this kind that are errors: a `match
  mut` arm that uses the list element it matched, a `match` arm that changes
  an element while it views its member, a changed element inside another
  element beside a view or another argument from the same list, and a view selected with an
  index of the wrong type.
- A class field such as `left: indirect Node | None` is one pointer, and a
  function that returns a tuple such as `(Node | None, Node | None)` to a
  caller that takes it apart returns it without a box. Programs that split,
  join or walk trees no longer make boxes at each step.
- `aura build` no longer compiles functions of an imported module that the
  program never reaches. A program that imports `tensor` builds in about half
  the time.
- `json.encode` of a class or enum with a derived codec writes the document in
  one pass. Encoding records and writing them as text takes about half the time.
- An inner loop over a list in a class element, such as `for w in
  window.weights`, no longer copies the list at every step.
- A branch that tests a field through a view of a list element, such as `if
  slot.marked` after `view mut slot = self.slots[i]`, reads and changes the
  element where it lies.
- Tuples of numbers and booleans are kept unboxed in lists, class fields,
  parameters and returns, as copy classes are.
- `sort` with `key=` or `compare=`, trait methods on a list of several classes,
  and calls of a `def` kept in a class use each object where it lies, without a
  copy.
- `Deque` of numbers, tuples of numbers and copy classes, `list.get` on lists of
  them, tuple keys in dicts and sets, and loops over `d.items()` with tuple keys
  or copy-class values run without copying each value to a box. Popping an
  emptied `Deque` of numbers now reports the message of `list.pop()`, as every
  other empty `Deque` did, still with code AU4003.
- A list of functions, or of objects that hold functions, can start with
  elements and then grow in a loop. It failed to build with AU2999.
- A `for` loop over a `Range` held in a variable, a parameter or a field leaves
  it as it was. Built programs used the range up, so a second loop over it ran
  zero times. `aura run` was right.
- `wrapping_*` and `saturating_*` compute in generated code for every integer
  type up to 64 bits.
- `aura build` accepts five kinds of program that `aura check` accepted and
  it refused: a conditional expression that clones a list element, a loop
  whose body writes the list its `range` bound measures, an assignment to a
  nested element that reads the same list, a call that takes two fields of
  one element as `mut`, and literal arithmetic beside a `float32`.
- `examples/packages/inflate` unpacks gzip and zip files, and `aura verify
  --strict` proves that no input can crash it or make it read out of bounds.
  The proof does not cover correct output, which tests compare with zlib. See
  [A Proved Decompressor](docs/manual/proved-decompressor.md).
- `aura build` leaves out proved checks in every source module of a program.
  Before, only the entry module lost them.
- `aura build` also leaves out the bounds check of a proved write of a number
  or `bool` to a list element.
- One hard proof of a check that no run makes, such as a class invariant at a
  function boundary, no longer keeps every check in the program: a build
  gives it the full limit of `aura verify`.
- The verifier models `extend`, `xs + ys` and `[x] * n` on lists, and module
  constants: integers and `bool` in contracts and code, and lists of integers
  in code.
- Loops over rows of a nested list, such as `a[i][j] -= m * a[k][j]`, run as fast
  as loops over flat lists: each row is found once before the loop. Solving
  1,000 linear equations by elimination takes a tenth of the time.
- A read of an element through a view of a row, `view row = a[i]` and then
  `row[j]`, no longer copies the whole row.
- A call that passes a row to a function that changes it, `scale(a[i], 2.0)`, runs as
  fast as one that passes a flat list.
- Loops over rows of a nested list in a field, such as `self.rows[i][j]`, find each row
  once before the loop too, also when the loop adds to a field such as `self.total`.
- The verifier keeps the lengths of a list and of its rows over a loop that
  writes `a[i][j] = v`, and follows `a.swap(i, j)`. It proves the bounds checks
  of matrix code such as elimination with row swaps, and a release build leaves
  them out.
- `[x] * n` fills the list directly, without a temporary list.
- Fixed a compiler crash on `counts = [0] * 16` followed by
  `counts[i] += 1`.
- Fixed a crash when an imported module reads a constant that it imports
  itself with `from`.
- Fixed programs refused after they passed `aura check`: an unsigned value
  combined with `a if c else b` of two literals, and an integer combined with
  a constant expression, as in `x * (1 << 8)` or `x >> (2 * 2)`.
- Native programs run `math` functions, `**` on numbers and the methods of
  `numbers.Complex` 9 to 100 times faster, because the numbers no longer go
  through boxes. Results are the same to the last bit.
- `int128` and `uint128` arithmetic in native programs takes 1 to 12 ns in
  place of 230 or more.
- The manual now says that `math` functions return the same number on every
  platform. They always did: Aura brings its own math library.
- Proving a function that computes floats in nested loops over lists is much
  faster. An LU factorization that took 7.5 s to verify takes 0.1 s, and its
  index checks now show a counterexample in place of "could not decide".
- A loop that indexes a constant table, such as CRC-32, runs twice as fast.
- Fixed native programs that read wrong memory through a view returned from a
  function when the dictionary's key is a `copy class` with several fields.
- Fixed: a program from `aura build` could print a wrong number or crash in
  `for group in groups: for item in group.items:` when the class of `item`
  has a field such as an enum with a payload. The inner loop read freed
  memory. 0.18.0 and 0.19.0 are affected, and `aura run` was right.
- Fixed: a built program stopped with "a value was read after it moved out"
  on a method call such as `items[i].inner.key()`, when `inner` is a class
  with a `str` or another boxed field.
- Fixed: after a method call such as `x.inner.key()` on a class of scalars in
  a list element, a built program could read `x.id` from freed memory, print
  a wrong number, or crash. 0.15.0 to 0.19.0 are affected.
- Fixed: `aura build` refused `items.append(Item(label=Label(...)))` with
  "cannot place field" when `Label` is a class with a `str` field. 0.18.0 and
  0.19.0 are affected.
- Fixed: a built program that only read a module constant could stop with
  "a module constant cannot change", or read freed memory, when it looped
  over a list inside the constant.
- Fixed: a `for` loop over a `Range` held in a variable, a parameter or a field
  leaves it as it was. Built programs used the range up, so a second loop over
  it ran zero times. `aura run` was right.
- Fixed list expressions refused after they passed `aura check`: `xs + []`,
  `bytes + [0] * n`, `reals + [1]`, `xs += []`, and the same with a literal
  inside a conditional or `match`.
- `aura build --dev` builds a program for quick rebuilds. It keeps compiled
  code in Aura's cache, so a build after an edit compiles only what changed:
  the 460-line `sql_engine` rebuilds in about 0.35 s against 3.6 s
  before. The build proves the program, keeps every run-time check, and does
  not optimize. Its binary runs on the machine that built it.
- `aura build` generates code faster for programs that index lists. Code
  generation for `sql_engine` takes 0.34 s against 1.1 s.
- The manual has a page on [what proofs trust](docs/manual/trust.md): every
  part a proof relies on, the known gaps, and each trusted function of the
  standard library with its reason.
- Dictionaries that hold tuples of numbers are updated in place, a lookup
  that is followed by a read of the entry searches once, and loops over
  nested lists no longer copy rows they only read. `csv.parse` reads a
  record in one pass. A CSV report runs in 415 ms against 1,036 ms, and a
  join over two dictionaries in 656 ms against 3,648 ms.
- Objects held in a dictionary are read and updated in place, and a lookup
  with a tuple of numbers as its key builds no tuple. Updating a field of an
  object under a tuple key takes 28 times fewer instructions.
- `match mut table.lookup(row[1])` builds when `row` is a list inside another
  list. It passed `aura check` and failed in `aura build` before.
- Loops with `enumerate` and `zip` over lists and spans no longer box their
  elements. A step over `int64` elements takes about 1 ns against 290 ns.
- Reading JSON into a class with a derived `json.Codec` takes one pass over
  the document. Reading 70,000 orders takes 0.58 s against 4.6 s.
- `json.parse` reads decimal numbers with fewer steps. A document made mostly
  of coordinates takes about a quarter less time.
- Passing a slice such as `data[i:]` to a `Span` parameter costs the same as
  passing the list and a position. It took over three times as long before.

- A generator expression written directly in `sum`, `min`, `max`, `any`,
  `all`, `list`, `sorted` or `reversed` compiles to a plain loop for every
  range and built-in collection. `sum(w.len() for w in words if w.len() > 2)`
  over 20,000 strings takes 0.7 ms against 466 ms, and `list(...)` over a
  range of 20,000 takes 0.05 ms against 29 ms.
- A `for` loop over a generator expression, and a generator held in a variable
  that has one reader in the same block, also compile to a plain loop when the
  locals it reads never change. A stored generator of 20,000 items takes
  0.02 ms against 35 ms.
- A generator function that yields instances of a class of its own module runs
  without switching stacks, as one that yields numbers does: 0.01 ms against
  20 ms for 20,000 items.
- `sum(g) + k` and `g.collect()[0] + k` compile when the generator expression
  `g` reads a local. They failed with `AU4001`, because lowering lost the item
  type of a lazy adapter whose callback captures.
- The homepage shows a payments ledger that `aura verify` proves never creates
  or loses money and never takes an account below its limit. The program is
  `examples/proofs/payments_ledger.au`.

- Matching an enum or a union no longer copies what it holds. A `match mut`
  arm that appends to a list inside an enum, a call that reads an optional
  field of a tree, and a comparison of classes with a derived order in a heap
  use the value where it is. Loops over them that took quadratic time take
  linear time.
- A program may name an enum or class `Node`, `File` or another name a
  built-in module uses. Builds of enums that hold themselves several times no
  longer double in time with each variant, and their proofs finish.
- `match mut` works on a whole parameter and on an element that is passed on
  as `mut`.

## VS Code extension 0.19.0 — 2026-12-30

- Bundles language server 0.19.0. The semantic interface version stays 20.
- Each function shows whether it is proved, runtime-checked, trusted or
  failed, and the status bar shows the share of the active file that is
  proved. Quick fixes explain a check, suggest a `requires`, or mark a body
  as trusted.
- Quick fixes apply the compiler's suggested edits, and a file reports all
  its independent errors and warnings together.
- The grammar highlights the new proof syntax, such as `calc:` blocks and
  `reveal`.
- Debug builds started from the editor skip verification.

## 0.19.0 — 2026-12-30 (technical preview)

Aura 0.19.0 makes proof part of every build. `aura build`, `aura run` and
`aura test` verify the program first, each function has a proof status, and
a release build drops the stops it proves can never be reached. Release
archives carry the Z3 solver, so nothing else needs installing. Types can
state ranges and tensor shapes, proofs can be written step by step, and the
whole standard library is proved or trusted with a reason. New packages
start at the `strict` level. The language gains full closures, generator
expressions, lazy iterators and derived traits. The library gains `sqlite`,
`crypto`, `tz`, `csv`, `yaml`, `xml`, `zip`, `tar`, `zstd` and HTTP/2. New
commands are `aura repl`, `aura lint` and `aura bench`, and programs can be
built as C libraries and as WebAssembly. Compiled programs
run 15% fewer instructions than with 0.18.0 across the 34 cross-language
programs, and the median program takes 1.2 times Rust's time against 1.4.

Things that change existing programs:

- A function whose written contract or `assert` is not proved now stops
  `aura build`, `aura run` and `aura test`. Pass `--no-verify` to skip it
  for one command, or set `level = "off"` under `[verify]`.
- The first `aura build` of a program proves its checks and can take many
  seconds longer than with 0.18.0. Later builds reuse the proofs of unchanged
  code. `--no-verify` skips the proving, and keeps every check.
- Float `/`, `//` and `%` by zero give infinity or NaN instead of stopping
  the program.
- `aura verify --must-verify` is removed. Use `@verified` on the function.

- `aura build` leaves out the bounds, overflow, divisor, `assert` and
  contract checks it proves can never fail, and prints how many. Pass
  `--keep-proved-checks` to keep them all. `--debug`, `--no-verify`, level
  `off` and `--freestanding` builds keep every check, and so does
  `aura run`. `--remove-proved-checks` spends longer on finding checks to
  remove. The condition of a removed `assert` or contract check may still be
  computed, so a `forall` over a long list still takes time. See
  [Trust](docs/manual/verification.md#trust).
- `aura verify` accepts a negative `Duration`. It checks each wait instead:
  `sleep`, `select`, and the timeouts of tasks and queues need a duration
  that is not negative and at most 292 years. `Duration` comparisons and
  arithmetic are exact in code and contracts. See
  [Waits](docs/manual/verification.md#waits).
- `aura verify` proves `control.retry`, and a union pattern in a `match own`
  arm. `min` and `max` of a collection that may be empty are runtime-checked
  and no longer stop `aura run` at the `contracts` level. The same is true
  for a decorated function with a `requires`.
- An unproved `requires` of a function given to `map` or `filter` is reported
  at the line of that call.
- `aura new` creates packages at the `strict` verification level. Every
  check must be proved and every public function needs a contract before
  `aura run`, `aura build` or `aura test` starts. Set `level = "contracts"`
  under `[verify]` in `Aura.toml` to go back. Packages with no `[verify]`
  section and single files keep the `contracts` level. See
  [Verification levels](docs/manual/verification.md#verification-in-every-build).
- The [HTTP client](docs/manual/http.md) negotiates HTTP/2 over TLS and
  multiplexes requests. Use `protocol="http1"` to force HTTP/1.1 or
  `protocol="h2c"` for cleartext HTTP/2.
- [HTTP listeners](docs/manual/network.md#http-server) accept cleartext
  HTTP/2 and stream responses on either protocol. See the
  [event stream example](examples/io/http2_events.au).
- Generator expressions: `sum(x * x for x in values)` and
  `(line for line in lines if line)` make lazy iterators. Every
  `Iterator` has lazy `map`, `filter`, `take`, `skip`, `take_while`,
  `skip_while`, `enumerated` and `chain` adapters, and `count`, `fold`,
  `any`, `all` and `find`. See
  [Generator Expressions](docs/manual/expressions.md#generator-expressions).
- Tuples of numbers, `str` and `Duration` support `<`, `<=`, `>` and `>=`
  and sort lexicographically.
- `list.sort(compare=...)` and `sorted(..., compare=...)` sort with a
  function that returns a negative, zero or positive `int64`.
- F-string format specifications can contain replacement fields, such as
  `f"{name:<{width}}"`.
- Float `/`, `//` and `%` by zero give infinity or NaN, as IEEE 754
  specifies, instead of stopping the program. Integer division by zero
  still stops it.
- A lambda written in a `@trusted` function is trusted with it, so its
  body is not checked either.
- Build [WebAssembly](docs/manual/webassembly.md) commands for Wasmtime with
  `--target wasm32-wasip1`. Use `--target wasm32-unknown-unknown --lib` to
  call exported functions from JavaScript.
- A `lemma def` that calls itself, directly or through other lemmas, needs
  a `decreases` measure, and so does a `while` loop in a lemma body or a
  `by` block. Such erased proofs never run, so the verifier must know they
  end. Missing one is `AU2048`.
- `aura verify` reads the index an owned `for x in own xs:` loop takes as
  counting from the end, as it does at run time, so it checks the loop body.
  Each pass takes one element, so a counter the loop steps once a pass,
  such as `n += 1`, stays within the list's length.
- `aura build --remove-proved-checks` keeps the checks that evaluate a
  function's own `requires`. They were proved by assuming the clause itself,
  so a call from unverified code could pass with a wrapped value.
- `aura verify` checks each lane of `+`, `-`, `*` and unary `-` on
  `simd.I64x2` and `simd.I64x4` for overflow. These calls were reported
  proved with no checks even though a lane could overflow and trap.
- `aura verify` proves indexing in a stepped `for i in range(0, n, 4)`,
  in `range(stop=n)` and in `range(0, stop=n)`, and the count of
  `enumerate(xs, start=1)`, which it used to report as failed.
- The interpreter and native runtime [preempt tasks](docs/manual/concurrency.md#workers-and-scheduling)
  at scheduling checks after a 5 ms slice. Idle workers can take over
  scheduling a preempted task.
- Process startup and pipe setup run on the blocking-I/O pool when
  another task can run.
- Mark a [foreign declaration](docs/manual/ffi.md) with `blocking` to
  let other tasks run on the worker while the calling task waits.
- `aura check`, `run` and `build` report independent errors and warnings
  together. Use `--max-errors N` to set the limit and `--deny-warnings` to
  reject warnings. Apply [suggested edits](docs/manual/diagnostics.md)
  with `aura check --fix` or an editor quick fix.
- The book and every program under `examples/` are written proof first:
  each listing passes `aura verify --strict`, and the Docs workflow checks
  it with `python3 scripts/check_doc_examples.py --verify`. A listing that
  shows a proof failing on purpose is fenced `aura verify-fail:AU5101`.
- `aura lint` reports unused imports, unused private functions,
  unreachable code, comparisons with `true` or `false`, constant
  conditions, plain f-strings, naming slips and more, each with a stable
  code. `--fix` applies the safe edits, `--format json` prints one report,
  and the `[lint]` table of `Aura.toml` sets each rule's level. See
  [Linting](docs/manual/cli-and-tooling.md#linting). Unused imports,
  unreachable code and unused locals are the compiler's warnings
  `AU2200`, `AU2201` and `AU5001`: `aura lint` reports each once under
  that code, and its `[lint]` levels and `allow` comments silence them in
  `aura check`, `run` and `build` too.
- `aura repl` starts an interactive session that checks and runs each input
  and prints the value of a bare expression. See
  [REPL](docs/manual/cli-and-tooling.md#repl).
- Every function of the standard library's Aura source is proved or
  trusted with a reason, and public functions state what callers can rely
  on: lengths, ranges, shapes and success conditions across `collections`,
  `numbers`, `simd`, `tensor`, `sqlite`, `fs`, `http`, `image`, the archive
  modules and more. `aura verify --std all --strict` checks it and reports
  `AU5240` for a library function that is runtime-checked. Programs do not
  re-check the `ensures` of a proved library function at run time. See
  [Library Contracts](docs/manual/library-contracts.md#the-library-gate).
- `@trusted`, `@verified` and `@allow` may stand on methods of `impl` blocks
  and below `@property`.
- Decoding a JSON integer into a derived `float64` or `float32` field that
  cannot hold it exactly gives `DecodeErrorKind.OutOfRange` instead of
  trapping. `numbers.Complex.sqrt` of NaN with a zero imaginary part gives
  NaN instead of trapping, and a `Decimal` exponent past the limit reports
  "`numbers.Decimal` exponent overflow".
- Some library calls with arguments the runtime rejected now stop with
  `AU4009` at the library's `requires` rather than inside the library,
  such as an out-of-range SIMD `load` or a pooling stride below 1.
- `impl Eq for T`, `impl Hash for T`, `impl Ord for T`, and
  `impl Display for T` with no body derive the methods from the fields,
  for generic types too. `Eq` and `Hash` are new prelude traits.
  `impl[T] json.Codec for Page[T]` derives a codec for a generic type. See
  [Derived Implementations](docs/manual/generics-and-traits.md#derived-implementations).
- Printing a deeply nested value read out of a list that keeps records in
  place, such as a nested `json.Value`, no longer overflows a small task
  stack in compiled programs.
- Verification checks class invariants at mutex and queue boundaries,
  proves signed float ranges and checks tensor dtype and device contracts
  alongside shapes.

- CLI archives include [Z3](docs/manual/verification.md#bundled-solver)
  for offline verification on Linux, macOS and Windows.
- Compare two native builds with the MIR interpreter using
  `python3 scripts/proved-check-diff.py --sample`. The report records
  changes to standard output, exit status and runtime trap codes.
- HTTP uploads use the remaining file length when available.
  Set `http.Client(chunked=true)` to force chunks or `chunked=false` to
  require a length. The CSV parser scans quotes and delimiters in bulk.
  Compare round trips with `python3 benchmarks/csv/compare.py`.
- `csv.max_record_bytes()` exposes the 64 MiB record limit. Callers can
  prove that limit, the HTTP pool bounds, the meaning of `Response.ok()`
  and the validity of an empty TOML document. The runtime also checks
  the packed offsets, count and split results of regex searches.
  See [Library Contracts](docs/manual/library-contracts.md).
- VS Code shows each function's proof status and the share proved in the
  active file. Quick fixes explain a check, suggest a precondition or add
  a trust marker with an editable reason.
- Added [crypto](docs/manual/crypto.md) for SHA-2, SHA-3, BLAKE3, HMAC,
  secure random bytes, authenticated encryption, Ed25519, HKDF-SHA256,
  Argon2id and PBKDF2-SHA256.
- Fixed path validation in `zip` and `tar` extraction. With links enabled,
  the extractor resolves in-folder links created during the same call and
  checks tar hard link sources against the target directory.
- `fs.watch` accepts a positive `capacity` that defaults to 65,536 events.
  Handle `fs.WatchEventKind.Overflow` in exhaustive matches. Rescan the
  watched directory on overflow. `event.dropped` counts lost queue entries.
- [Library contracts](docs/manual/library-contracts.md) cover permissions,
  SQLite rows, archive read limits, image constructors and time zone
  offsets. A negative whole-entry read limit on an open zip or tar
  handle traps with `AU4009`.
- `view part = map[a:b]` lends the bytes of an `fs.Mmap` or `fs.MmapMut` as a
  `Span[uint8]` without copying them, with no 256 MiB cap, and a
  `Span[uint8]` parameter takes `map[a:b]` or `map` directly. The view is a
  shared loan: `close()` and the writing methods wait for its last use, and
  `view mut` over a mapping reports `AU3004`. See
  [Zero-Copy Byte Views](docs/manual/filesystem.md#zero-copy-byte-views) and
  ADR-0240.
- Proof steps tell `aura verify` how a check follows. `assert cond by hint`
  proves one `assert` with a lemma call or other hints whose facts stay
  local to it. A `calc:` block proves a chain of `==`, `<`, `<=`, `>`, `>=`
  or `!=` steps, each with its own `by` hints, and reports a failing step
  on its line. `opaque spec def` hides a helper's body until `reveal name`.
  A recursive `spec def` may state `decreases`; once the measure is proved,
  it unfolds as deep as a proof needs, so proofs by induction over it work.
  A quantifier takes `trigger=term` to choose the solver's pattern. All of
  these are erased when the program runs. See
  [Proof Steps](docs/manual/contracts.md#proof-steps) and ADR-0241 to
  ADR-0243.
- `aura verify --stability` asks the solver again about each proved check
  with random seeds 1 to 3 and half the time limit, and warns with `AU5165`
  about a proof that does not hold up. See
  [Proof Stability](docs/manual/verification.md#proof-stability) and
  ADR-0244.
- The core library modules carry contracts (ADR-0202). `time.DateTime`
  states its ranges as invariants, and its field methods promise theirs, so
  a caller can prove that `moment.month() - 1` is a valid index of a
  12-element list. `rng.next_int(lo, hi)` needs `lo < hi` and returns a value
  in `[lo, hi)`, `rng.next_float()` one in `[0.0, 1.0)`, and `rng.shuffle`
  keeps the length. `aura verify` follows the shapes of tensor `permute`,
  `slice`, `expand`, `softmax` and `log_softmax`, and of Array `permute` and
  the reductions along an axis. See
  [Library Contracts](docs/manual/library-contracts.md).
- `aura verify` no longer proves a program that takes `min`, `max` or `mean`
  of an empty tensor: the call is a check the runtime makes.
- `time.from_unix_ms` returns `Err` for a count near the smallest `int64`
  instead of stopping with `AU4002`.
- `aura build`, `aura run` and `aura test` verify the program first, through
  the proof cache. At the default level, `contracts`, a function whose
  written contract or `assert` is not proved stops the command with
  `AU5151`. A package picks `contracts`, `strict` (every check) or `off` with
  `[verify] level` in `Aura.toml`. `--no-verify` skips the step for one
  command and says so. `aura test` verifies the package modules the tests
  import, not the test files' own asserts. See
  [Verification in Every Build](docs/manual/verification.md#verification-in-every-build)
  and ADR-0224.
- [Zstandard](docs/manual/zstd.md) compresses byte lists and streams files
  with bounded decoding. The `tar` module reads and writes `.tar.zst`.
- The verifier looks for Z3 or cvc5 in a `solver` folder next to the `aura`
  executable before `PATH` (ADR-0225). When a build finds no solver, the
  built-in proof engine answers alone, the rest stay runtime checks, and the
  build prints `AU5152`.
- New diagnostics: `AU2151` (invalid `[verify]` section), `AU5151`
  (verification stopped the build), `AU5152` (no solver), `AU5153`
  (verification skipped) and `AU5154` (program not verified).
- Standard library functions carry contracts that `aura verify` uses at
  each call: `random.secure_int` and `secure_bytes`, `numbers` signs,
  comparisons, `pow` and `factorial`, collection lengths, integer `simd`
  lanes, and the prelude's `Ord` and integer `From` methods. A library
  `requires` a call does not prove, and an `Array` or `tensor` bounds or
  shape rule, leaves the caller runtime-checked rather than failed.
  `aura verify --std <module|all>` proves a std module against its own
  contracts. A bad `secure_int` range or negative `secure_bytes` count now
  traps with `AU4009`, not `AU4003`. See
  [Library Contracts](docs/manual/library-contracts.md), ADR-0238 and
  ADR-0239.

- `aura test --contracts` runs generated calls and reports the arguments
  that break a runtime check. See
  [Testing Contracts](docs/manual/verification.md#testing-contracts).
- Added `aura bench` for native release benchmarks, with adaptive sampling,
  JSON output, and named baselines with a regression threshold.
- The HTTP client supports HTTP and HTTPS proxies, opt-in cookie jars,
  ordered repeated response fields, and streamed file and generator uploads.
- `aura doc --html DIR` writes searchable offline API docs with type and source links.
- `aura fmt` and editor formatting read the package's optional `[fmt]` settings.
- `aura test --coverage` reports line and branch hits by file. It writes an
  HTML report and can also export an LCOV tracefile.
- Added the `csv` module for reading and writing UTF-8 CSV. File readers
  stream records, with optional header-based dictionaries and typed errors.
- Added YAML documents and streams, XML pull readers and trees, and typed
  TOML values to the standard library.
- `fs.File` gains `seek`, `seek_relative`, `seek_from_end`, `tell` and
  `truncate`. Positions count what the program has read and written: buffered
  writes land before a move, and bytes read ahead for `read_line` do not
  count. See [Filesystem](docs/manual/filesystem.md).
- An `fs.Mmap`, `fs.MmapMut` or `fs.Watcher` the program drops without
  calling `close()` is now unmapped or stopped when its last owner goes out
  of scope. Programs that import `fs` without building these handles carry
  no drop-hook code for them.
- `aura build --lib -o <file>` builds a program as a C library: a shared
  library (`.so`, `.dylib`, `.dll`) or a static one (`.a`, `.lib`), with a
  generated C header. Its `export "C"` functions may take and return `str`
  and may use the whole runtime, tasks included. C, Python (`ctypes`) and
  other languages call them from any thread. A trap returns zero and leaves
  the diagnostic in `<name>_last_error()`. See
  [C Libraries](docs/manual/c-libraries.md), ADR-0205 and
  `examples/c_library`. New diagnostic `AU2098`.
- A `def(...) -> R` value can hold a closure that only reads its captures:
  pass it as an argument, store it in a field, list or dictionary, return it,
  or merge it in a conditional. Copies share one environment counted by
  reference. A closure that changes or consumes a capture still needs
  `Callable[mut ...]` or `Callable[own ...]`, and a closure stored as `def`
  cannot capture a `Queue`, `Task`, `sync` value, trait object or owned
  callable, so these values cannot form reference cycles.
- Lambdas can write their parameter types and result in parentheses,
  `lambda (value: int64) -> str: ...`, and take an indented statement body
  when the colon ends the line.
- Add `aura verify --mutate` to measure which function body changes a contract rules out.
- Add an agent evaluation suite for contract-first Aura, plain Aura and Python.
- Every function now has a proof status: proved, runtime-checked, trusted, or
  failed. `aura verify` prints the counts after each summary, and
  `aura verify --report` prints each function's status and the proved share.
  The JSON report gains `function_statuses`, `status_counts` and `todo`.
- `@verified` above a function or method requires every check to be proved,
  and replaces `aura verify --must-verify`, which is removed.
- `@trusted("reason")` marks a function whose body is not proved. Callers are
  verified against its contract, which stays a runtime check.
- `todo` alone on a line is a stub body: the function checks against its
  contract, a run that reaches it stops, and `aura verify` reports `AU5150`.
- New diagnostics: `AU2150` (invalid proof status marker) and `AU5150`
  (`todo` stub).
- `aura verify` has a built-in proof engine (the new `aura-proof` crate):
  linear integer arithmetic, equalities and array reads after writes are
  proved inside the compiler, in milliseconds and with the same answer on
  every machine, before the solver is asked. On the repository's fixtures
  it proves 88% of the checks Z3 proves with no solver call. It only
  proves: other checks, and every counterexample, still come from the
  solver. `--engine off` turns it off, and `--engine check` asks the
  solver about every check it proves and reports a disagreement as
  `AU5123`. The JSON report counts `engine_proved`.
- Refinement types: `T where condition` on a parameter, a result, a class
  field or a type alias (`type Percent = int64 where 0 <= self and self <=
  100`). Each refinement is a `requires`, `ensures` or class `invariant`,
  checked at run time and proved by `aura verify` like one. `AU2160` marks
  a refinement where no contract can carry it.
- Tensor shape types: `Tensor[float32, (B, T, C)]` on a parameter or a
  result states the tensor's shape as a contract. An axis is a size, a
  name (a parameter, or a size named where it first appears) or `_`. A
  call with the wrong shapes fails with `AU4009`, and `aura verify` proves
  shapes at each call. `AU2161` and `AU2162` mark misplaced shapes and bad
  axes.
- `aura verify --format json` writes schema version 2: each check has a
  stable `id`, the `path` of branches a failing run takes, and a `fix`
  category; counterexample values are typed.
- `aura verify --explain <id>` prints one check with its counterexample,
  path and fix. `--report` lists the ids of open checks.
- Z3 limits are now counted in resource units (`:rlimit`) with fixed seeds,
  so a check near the limit gets the same answer on fast and slow machines.
  A few bit-vector queries still end on the wall clock, now twice the limit.
- A decorated function keeps its `requires` and `ensures`: callers are
  verified against them, and a run checks them around the decorators, so a
  decorator that breaks the `ensures` now stops the run with `AU4009`.
- Added the `tz` module for named IANA time zones (`tz.get`, `tz.local`, `tz.utc`, `tz.available`, `tz.TimeZone`, `tz.ZonedDateTime`, `tz.Disambiguation`, `tz.Error`) with explicit DST gap/fold disambiguation, `%Z` formatting and parsing, RFC 9557 strings, system zoneinfo lookup with bundled pure-Rust fallback, and zero binary size overhead for programs that do not import `tz`.
- Extended the `fs` module with `fs.truncate`, `fs.metadata`, `fs.symlink_metadata`, `fs.permissions`, `fs.set_permissions`, `fs.create_dir_all`, `fs.remove_dir`, `fs.remove_dir_all`, `fs.copy_file`, `fs.copy_dir`, `fs.walk`, `fs.mmap_read` / `fs.Mmap`, `fs.mmap_write` / `fs.MmapMut`, and `fs.watch` / `fs.Watcher`.
- `image`: added pure Rust decoding for GIF (including composited animated GIF
  frames via `image.Frame`, `image.decode_gif_frames`,
  `image.decode_gif_frames_up_to`, and `image.read_gif_frames`), static lossy
  (VP8) and lossless (VP8L) WebP, and BMP (1-, 4-, and 8-bit palette, 24-bit
  BGR, and 32-bit BGRX/BGRA), plus BMP encoding via `image.encode_bmp`,
  `image.encode(..., image.Format.Bmp)`, and `image.write`.
- Standard library: added the builtin `sqlite` module with bundled SQLite,
  file and in-memory connections (`sqlite.open`, `sqlite.open_read_only`,
  `sqlite.open_memory`), `sqlite.Value`, typed `sqlite.Error` carrying primary
  and extended SQLite error codes, prepared statements with positional and named
  parameters, typed row reads, dictionary and fixed-arity tuple helpers, and
  `with`-scoped transactions that automatically roll back on exit without
  commit.
- Standard library: adds pure-Rust streaming `zip` and `tar` (including `.tar.gz`) archive modules with safe-by-default extraction limits against path traversal, symlink and hardlink escapes, and decompression bombs.

## VS Code extension 0.18.0 — 2026-11-29

- Bundles language server 0.18.0. The semantic interface version stays 20.
- The grammar highlights `const`, typed `asm` blocks and their clauses,
  `impl Trait for Class by field`, packed and aligned C records with
  bit-fields, and the machine type modifiers.
- Suites that a `build` condition leaves out of the current target are
  dimmed. Hover and go to definition still work on the declarations in them.
- **Aura: Freestanding** (`aura.freestanding`) and
  **Aura: Freestanding Target** (`aura.freestandingTarget`) check, navigate
  and verify kernel or firmware code in the freestanding profile. Hosted
  checking stays the default.
- A saved change to `Aura.toml` refreshes open documents.

## 0.18.0 — 2026-11-29 (technical preview)

Aura 0.18.0 evaluates code at compile time and selects code by target,
adds class items (delegation to a field, property setters, `__drop__` and
method decorators), C record layout control and bit-level integer
operations, and gives freestanding builds typed assembly and a heap with
`str`, lists, unions and dictionaries. `aura verify` models much more of
the language, can cross-check its proofs with a second solver, and stops a
solver that ignores its time limit. Tensors gain `float16` and attention
that reads heads in place on CUDA, and the Metal device runs the newer
operations. Packages, the network stack, the parsers and the proof cache
are hardened against hostile input. Compiled programs run faster across
the board: the 34 cross-language
programs take 9.6 seconds against 15.5 with 0.17.0, run half the
instructions, and the median program takes 1.5 times Rust's time against
2.7.

- `aura verify` decides more checks in time: with Z3, a check still open
  after one second is asked again in two fresh solvers, as a problem on its
  own and in a scope, and the first decisive answer wins. On the run-pass
  fixtures this leaves about a third as many checks undecided.
- `aura verify` stops a solver that has not answered a little past its time
  limit, reports the check as undecided, and goes on with a fresh solver.
  Before, a solver that ignored its own limit stopped the run.
- `aura verify --cross-check` asks a second solver, cvc5 for Z3 and Z3 for
  cvc5, about every check the first one proves, and reports a disagreement
  as `AU5123`. `--cross-solver <path>` names the second solver.
- Packages: a package fetched from git can depend only on paths inside its
  own checkout and on remote git sources. A locked git `rev` must be a hex
  commit id whatever its selector. Git runs in the checkout or the cache
  directory, ignores `GIT_DIR` and the repository aura was started in, and
  does not recurse into submodules. An `[ffi] library_paths` entry may not
  contain `:` or `$`, and `aura build` refuses to record such a run path.
- `aura verify` uses its proof cache only when the directory belongs to the
  current user and no other user can write to it, and trusts only entries
  signed with the cache's private secret. Entries from earlier versions are
  solved again once.
- Speed: a lookup with a `str` key in a dictionary or set of eight
  entries or fewer compares each entry's bytes in place. The
  `interpreter` benchmark runs 3.6% fewer instructions.
- Speed: a `Result` that a function returns and its caller matches or
  unwraps with `try` no longer allocates. `bank_ledger` runs half the
  instructions it did in 0.17.0.
- Checker: more ownership and narrowing rules hold in every position.
  - An `is None` test no longer applies after a `[mut x]` closure capture
    of the tested place, after a write through a `view mut` of it, or after
    a match guard that changed it. A guard's moves and changes also hold in
    the arm body of a `match own` and in every later arm (`AU2014`, `AU3001`).
  - A move before `break` reaches the code after the loop, a move before
    `continue` or in a `while` condition counts as a loop-carried move.
  - A closure or view used in a loop body stays borrowed until the end of
    the body, including in a sibling `if` or `match` branch, and a use in
    a `match` expression guard keeps it borrowed (`AU3002`).
  - A union is Transfer only when every member is, so
    `sync.Mutex[Generator[int64] | None]` reports `AU3008`.
  - Implementing a trait whose default method copies `T` values with a
    closure, task, resource or handle type reports `AU3007` or `AU3009`.
  - A view-returning call through any callee expression, such as
    `h.fns[0](xs)` or a `dyn Trait` method, cannot be stored in an owned
    binding (`AU3010`). A view returned from below a list element or dict
    entry borrows the whole collection.
  - A dynamic dict key overlaps a literal one, a returned-view receiver
    borrows its origin for the call, and `xs[xs.pop()]` reports `AU3002`.
- Runtime: a dropped generator whose `with` exit traps traps the caller on
  the MIR backend too. The native backend no longer leaks a closure boxed
  into a union inside a list, dict, tuple or class field, and runs a
  generic function over a union such as `T | int64` when `T` sorts before
  the other member.

- Speed: `swap` on a list of a copy class, and an append to a list held
  in a field or in a list of lists, are compiled in place. `graph_paths`
  runs half the instructions it did in 0.17.0, and `order_book` two
  thirds.
- A long chain of `indirect` enum variants, such as a linked list of
  hundreds of thousands of `Cons` cells, is dropped, compared with `==`,
  and copied without running out of stack, in a task, in a generator, and
  on the main task, under `aura run` and in native builds.
- The compiler reports a diagnostic instead of stopping or stalling on
  several inputs. An `extern "C"` union whose name or member name is
  reserved where its generated declarations use it, such as `view`, `dyn`
  or `__invariant__`, is `AU1101`. Each extra item of a `with` header
  counts against the nesting limit of 128. An inferred tuple type of more
  than 65,536 type nodes is `AU2999`. A `match` on a wide tuple whose arms
  leave most elements as `_` and a long chain of method calls such as
  `x.wrapping_add(1).wrapping_add(1)...` compile in time linear in their
  size.
- `aura verify` proves more on paths it used to accept. The error path of
  `try` proves the function's `ensures` and the class invariants of its
  `mut` parameters and of `self`. `==` of dicts with float values compares
  them as numbers, so `0.0` equals `-0.0`. A `mut` parameter of a
  contracted callable alias proves that what is stored in it keeps the
  contract. Each position `enumerate(xs, start)` counts in a contract must
  fit an `int64`. Arithmetic and conversions on `int128`, `uint128`,
  `intsize`, and `uintsize` are reported as not modeled (`AU5104`) instead
  of being skipped.
- Speed: a loop written `for j in range(i + 1, n)` reads and writes list
  elements without bounds checks when the outer loop proves the range, and
  a function that only calls small leaves keeps no frame record. `nbody`
  runs 40% fewer instructions than in 0.17.0, and `image_filters` and
  `bytecode_vm` about a quarter fewer.
- Speed: `d[key]` on a dictionary of numbers or `bool` returns the value
  without a box (`interpreter` runs a third fewer instructions), a `for`
  over a short literal of numbers builds no list, and lists cost less to
  create and grow.
- Speed: a local `str` is kept as its pointer and length instead of a
  box, and reads of a `str` field, list element or dictionary key take
  the text where it lies. `markdown_render` runs a quarter of the
  instructions it did, and `http_stream` and `file_io` under half.
- Speed: chains of `str` `+`, `x = x + y`, splits, number parses and
  stream reads make fewer copies, and a sort of `str` compares a prefix
  first. `sort_records` runs a third of the instructions it did.
- Speed: a list element or field of a copy type is lent in place, a
  callee that only reads an element's scalar fields gets no copy, and a
  function's slow paths no longer rejoin its hot loop. `order_book` and
  `lzw_compress` run about 40% fewer instructions. Across
  `benchmarks/cross_language/` the median program runs 1.8 times Rust's
  instructions, down from 2.4.
- Pure module constants are evaluated during compilation. Write `const` to require a build-time result. Freestanding code can read computed constant tables.
- The `build` module exposes target properties and features. Conditional suites select imports, foreign declarations, class members and functions. Pass `--cfg` on the command line or set defaults in `[build.cfg]`. `aura check --all-targets` checks the supported targets.
- The editor dims inactive suites and provides navigation for identifiable declarations in them.
- Freestanding x86-64, AArch64 and RISC-V programs can use typed assembly,
  machine entry and placement attributes, and privileged operations in
  `mem`. The new x86-64 `--kernel` profile disables the red zone and
  vector registers. The QEMU kernel example now boots an x86-64 board
  and returns from breakpoint and timer interrupts.
- Freestanding modules can keep writable state in `.data` and `.bss`. Use `fixed[T, N]` for inline arrays and `ptr[T]` for typed access to cells, elements and C fields.
- C records support packing, explicit alignment, unsigned bit-fields, C layout queries and writable union members.
- Integers gain rotations, bit counts and byte swapping. Freestanding functions can use 128-bit integers. Memory atomics support 8-, 16-, 32- and 64-bit cells and explicit memory orders.
- Forward a trait and its supertraits to an owned field with `impl Trait for Class by field`. A suite can override individual methods.
- Pair a computed getter with `@name.setter` to accept assignment and compound assignment on a mutable receiver.
- Define `__drop__(mut self)` to run cleanup when ownership ends, including collection release and trap recovery.
- Apply callable decorators to instance and associated methods. Instance methods pass their receiver as the first argument.
- Freestanding builds have a heap. `mem.alloc`, `mem.free`, and
  `mem.realloc` hand out blocks of memory at a `uint64` address, and
  `mem.heap_add_region` names the memory the heap may use. They call three
  allocation hooks, the C symbols `aura_alloc`, `aura_free`, and
  `aura_realloc`. A program that defines none of them gets an allocator
  written in Aura, which `aura build --freestanding` compiles into the
  object as weak symbols, so the build still writes one object and links
  nothing. In a hosted program the same functions use the process
  allocator. The values the language keeps on a heap, such as `str` and
  `list`, are still not available in a freestanding build.
- Freestanding builds compile tuples, enums, and `Result` whose parts are
  all numbers, `bool`, classes of those, or other such tuples and enums,
  with `match` and `try` on them. The compiler keeps each in machine words with no
  heap. An enum that holds a collection or a union is still reported as
  `AU2052`.
- Freestanding builds compile dictionaries with `int64`, `uint64`, or
  `str` keys: literals, `d[key]`, `d[key] = value`, `key in d`, `len`,
  `is_empty`, `keys`, `values`, `items`, and `clear`. The hash table is
  written in Aura and keeps the order the keys were added in. `clone` of
  a text is available too.
- Freestanding builds compile unions of values that own heap memory,
  such as `str | None` and `list[int64] | None`, as locals, parameters,
  results, fields, and list elements, with `is None` and `match` on them.
- Freestanding builds compile `str`: literals, values in locals, classes,
  tuples, and enums, `+`, the comparisons, `len`, `byte_len`,
  `starts_with`, `ends_with`, and `contains`. A `str` lives in a counted
  block from the allocation hooks, and its operations are written in
  Aura. A foreign function takes a `str` value as an address, or as an
  address and a length. An f-string may hold text, integers, and `bool`.
  Indexing, the other text methods, and floats or format specs in
  f-strings are still reported as `AU2052`.
- Freestanding builds compile lists of integers, floats, `bool`, text,
  classes, tuples, enums, and lists: literals, `append`, `len`,
  `is_empty`, `pop`, `insert`, `swap`, `reverse`, `reserve`, `clear`,
  element reads and writes, `view` of an element, and `for` loops. A list releases what its
  elements own when its last reference goes. A list is a counted header and a buffer that
  grows through `aura_realloc`, and its operations are written in Aura.
  An index out of range calls the trap hook with code 3.
- Freestanding builds compile an enum with an `indirect` payload of its own
  type, such as a list or a tree. Each such payload lives in a block from
  the allocation hooks with a reference count, and the program frees
  every block when its last reference goes. Classes, tuples, and `Result`
  may hold such an enum, and `match own` and `try` work on them.
- Tensors: `Tensor[float16]` holds IEEE half-precision floats. It takes
  and gives `float32` numbers and arrays, rounds every result to the
  nearest half, and does not mix with `float32` in one operation.
  `to_float16()` converts a tensor, `load_float16` reads a safetensors
  tensor of any float width as halves, and `save` writes halves as
  `F16`. On the CUDA device the tensor is stored as halves and its
  products are cuBLAS half products. On the Metal device it stays in
  host memory for now.
- Tensors: `tensor.linear` and `tensor.layer_norm` compute what the
  layers compute for float tensors of any dtype, and
  `scaled_dot_product_attention` takes any float dtype, so a trained
  transformer runs in half precision.
- Tensors, CUDA: the products of an attention read the heads of the
  queries, keys and values where they lie in their rows. The three
  copies a layer made to split the heads are gone.
  `AURA_TENSOR_HEADS_IN_PLACE=0` turns this off.
- Benchmarks: `benchmarks/tensor/gpt2.au` runs GPT-2 with its real
  weights in `float32` and `float16`, and `benchmarks/tensor/nanogpt.au`
  trains a character model on a real text, each beside the same program
  in PyTorch.
- Tensors: the Metal device runs `tanh`, `sigmoid`, `erf`, `slice`,
  `index_select`, `index_add`, `cat`, `expand`, `argmax`, `argmin`, and
  the random tensors on the GPU. They ran on the CPU before. Tensors
  evaluated together, such as the weights of an optimizer step, run as
  one MPSGraph, so a training step computes its forward and backward
  pass once. `AURA_TENSOR_TRACE=1` prints one line for each Metal run.
- Performance: text-heavy programs do less work. Making and freeing a `str`
  costs about half as much; each later step of a chain of literal `replace`
  calls reuses the string the step before it made; `split` with a literal
  separator makes no value for the separator; appending a string that was
  just built to a list moves it; `out.extend(text.to_bytes())` appends the
  bytes without a list in between; and `{value:02}`-style padded integers
  format without allocating. On the cross-language programs,
  `markdown_render` runs 47% fewer instructions, `template_render` 26%,
  `csv_aggregate` 16% and `word_freq` 14%.
- Speed: `d.remove(key)` builds no `Lookup` value when its result is
  matched or dropped, and takes about a quarter of the instructions. A loop
  over `d.items()`, `d.keys()` or `d.values()` with number, `bool` or `str`
  keys and values walks the dict and makes no list: one entry of an
  `items()` loop went from about 4,000 instructions to about 250.
- Speed: a `str` read from a list only to be looked up, as in
  `words[i] in seen` or `table.get(words[i])`, is no longer copied first.
  A membership test takes about a third of the instructions.
- `aura verify` no longer reports a made-up counterexample for a check that
  reads the result of a step it does not model, such as `split`, an
  f-string, a slice, `sort`, a comprehension, `sum`, or a bit operation.
  Such a check is reported as not modeled (`AU5104`), and the message names
  the step and its line. A real failure beside such a step is still a
  failure.
- `aura verify` reports `AU5120` for a function whose `requires` clauses and
  class invariants can never hold together, and does not count it as
  proved.
- `aura verify` prints how many open checks failed, are not modeled, or are
  undecided, and the JSON report carries `failed`, `not_modeled` and
  `undecided` counts.
- `aura verify` reasons about `Span[T]` and list views like lists: `len`,
  indexes, and elements, in code and in contracts. A write through a `mut`
  span or view now reaches the viewed list in the proof; before, an
  assertion about the list after such a call could be proved wrongly.
- `aura verify` checks every `Array[T]` element read and write: the rank
  and each coordinate. Before, an `Array` index created no check at all.
- `aura verify` assumes a class's invariants in the methods of its
  `impl Trait for Class:` blocks, proves them again when a `mut self` one
  returns, and proves them wherever such a method is called or an object
  becomes a trait object.
- `aura verify` keeps what a call cannot change: after a call, a `mut`
  argument keeps the value of every field the callee never writes, so two
  `push` calls in a row prove without an `ensures` for the untouched
  fields.
- `aura verify` proves the body of a generator function with its `requires`
  clauses known, and reports its checks under the generator's name.
- `aura verify` models more of the language, in code and in contracts:
  - lists: `in` and `contains` on `int`, `bool`, and `str` elements; slices
    without a step, whose bounds are now a check; `sorted`, `sort`, and
    `reverse`; the length of a comprehension; `min` and `max` of a
    non-empty list; lists of lists, including writes inside a row;
  - integers: `&`, `|`, `^`, `~`, `<<`, and `>>` on every width up to 64
    bits, with a check that a shift count is in range and that `<<` loses no
    bits; the `wrapping_` and `saturating_` methods; `**`; and `as`
    conversions in contracts; `math.floor`, `ceil`, `trunc`, `sqrt`,
    `isqrt`, `factorial`, and the `is_nan` family;
  - text: `split`, `lines`, `find`, indexing and slicing (now checked),
    `strip_prefix`, `strip_suffix`, `split_once`, f-strings, and `str(x)`,
    with length bounds for `trim`, `replace`, and the case methods;
  - lambdas and local `def` functions called where they are made, with the
    values they captured, by value or by reference, and bound methods;
  - class invariants of objects stored in fields, tuples, optional values,
    `Result` and enum payloads, and lists; `match` as an expression and
    every decidable arm pattern; calls on a union-typed value, whose
    members' contracts now apply; `==` between unions and enum variants.
- `aura verify` models `control.recover` of a named function (`Ok` with the
  function's `ensures`, or `Err`), keeps what is known about a value inside
  a held lock, and checks tensor shapes: `matmul`, broadcasting,
  `reshape`, `transpose`, reductions along an axis, and `item`, with
  `shape()` and `len()` readable in contracts.
- `aura verify` names an enum variant in a counterexample instead of its
  index, and reports a recursive spec function that needs more than eight
  levels as not modeled instead of failed.
- `aura verify` no longer proves an assertion about a local that a lambda
  changed through a view it captured.
- `aura verify` with no path, a directory, or several files verifies every
  module of a package and prints each file's summary and one line of
  totals. Such a run fails only when a check failed, a file does not
  compile, or a `--must-verify` function is open. `--deny not-modeled`,
  `--deny undecided` and `--deny all` make the other outcomes fail it too.
  A run on one file is unchanged: it fails unless every check is proved.
- `aura verify --must-verify <function>` reports `AU5122` when the named
  function has a check that is not proved.
- `aura test --verify` verifies the package before it runs the tests.
- `aura verify` on one file says how many imported modules it did not
  check.
- `aura verify` verifies the statements a module writes outside every
  function, and reports them as `<module>`. Before, they were not checked.
- `aura verify` reports a check in a copy of a function made for a
  generator argument once, under the function's own name. Before, it was
  reported a second time under a name starting with `__aura_with_`. A
  module constant's initializer is reported under the constant's name.
- Speed: more text steps make no copy that is thrown away. `join` builds
  its result in one pass; `value.clone()` on a temporary that is released next
  hands the temporary over; `map[key].clone()` on a `dict[str, str]` is one
  lookup; `out.append(texts[i].clone())` copies the element straight into the
  list; and a new `dict` takes its key and value types without comparing type
  names. `template_render` now runs 39% fewer instructions than in 0.17.0.
- Images: decoding checks a PNG's declared size against its compressed
  data and allocates every pixel buffer fallibly, and `resize` checks its
  target size before it allocates. An image too large to hold reports
  `AU4005` instead of aborting the process.
- Tensors: safetensors headers are capped at 100 MiB and 64 dimensions per
  shape, and every tensor's byte size is checked, so a malformed file
  reports an error that names the tensor instead of aborting.
- Regex: `replace` and `replace_all` stop with `AU4005` at the string
  limit while they build, a pattern table holds at most 65,536 patterns and
  64 MiB, and the per-thread cache keeps at most 64 compiled patterns.
- Numbers: `Decimal` normalization takes logarithmic steps, and
  `BigInt`/`Decimal` arithmetic, radix conversion and formatting check the
  result size against the string limit first, reporting `AU4005`.
- Text encodings: decoded and encoded results are capped at the string
  limit and reserved fallibly (`AU4005` `encoding_too_large`).
- JSON: looking up a key in an object of 16 or more entries uses an index,
  and `json.entries` collects in linear time.
- `str.join`, `replace`, `to_lower`, `to_upper`, `chars` and
  `list.extend` check their result against the string or list limit before
  they allocate, and report `AU4005` instead of aborting.
- Formatting a float with more than 65,535 decimal places pads with zeros
  instead of panicking. `AURA_WORKERS` above 4,096 is refused with `AU4006`.
- TLS: a CA file given to a TLS client or the `http` client replaces the
  built-in roots instead of adding to them. A CA file with no certificate
  is an error.
- HTTP: requests with duplicate `Host` or `Content-Length` headers, a
  `Content-Length` that does not match the body, or a `Transfer-Encoding`
  header are refused before they are sent. The server refuses a request
  with both `Transfer-Encoding` and `Content-Length`, a head line ended by
  a bare LF, or chunk framing that is not strict hex with CRLF. Request
  heads are capped at 64 KiB and chunked trailers at 16 KiB.
- `http` client: at most 32 interim (1xx) responses, 64 KiB of trailers and
  one line of data per server-sent event are read; compressed bodies are
  decoded in bounded steps; chunk framing is read strictly; and a redirect
  from `https` to `http` is refused.
- Networking: a listener's `accept` and a UDP socket's `recv`, `recv_from`
  and `send_to` no longer hold the socket's lock while they wait, so other
  tasks on the same worker can use the socket meanwhile. `accept` goes on
  past a client that aborted its connection.
- `HttpListener.accept` closes a client whose request fails and waits for
  the next one, instead of failing: a transfer coding other than `chunked`
  gets 501, and each client has 30 seconds to send its request. A response
  write times out after 30 seconds.
- WebSockets: `WebSocketListener.accept` drops a client whose handshake
  fails or takes over 10 seconds and waits for the next one.
  `websocket_connect` refuses a URL that is not `ws://` or `wss://` before
  it connects. `recv_text` and `recv_bytes` skip ping and pong frames
  instead of returning `None`, and a send that had to wait no longer sends
  its message twice.
- `close` on a TLS stream or WebSocket that another task is using returns
  at once and shuts the socket down, so the other task's wait ends, instead
  of waiting for that task without a limit.

## VS Code extension 0.17.0 — 2026-11-24

- Bundles language server 0.17.0. The semantic interface version stays 20.
- The grammar highlights byte strings and their escapes, `extern "C" union`
  declarations, and a local `def` with its capture list.
- Completion and hover from `aura lsp` cover the methods of the new
  `numbers`, `collections` and `sync` types, and local functions with their
  captured bindings.

## 0.17.0 — 2026-11-24 (technical preview)

Aura 0.17.0 makes closures first-class, adds local functions, and grows the
library: set algebra, byte strings and text encodings, arbitrary-size
integers, exact decimals and complex numbers, ordered collections, shared
state between tasks, an image module, and recovery from a trapped call. The
C interface gains array fields, unions, struct arrays and text in
callbacks, and a raylib package shows it drawing graphics.

- A local `def` declares a typed closure with a statement body. It can take an explicit capture list and call itself when its environment permits shared calls.

- Language: a closure is stored without ceremony. A lambda, a function, a
  bound method, or a local that holds a closure packs where a
  `Callable[...]` or `TaskCallable[...]` type is expected: an annotated
  binding, an argument, a field, a list, set, or dictionary element, a
  `return`, and each arm of a conditional or `match` expression. A type
  alias called as a constructor is no longer needed, and `AU2015` no longer
  reports implicit erased storage. The constructor stays valid and is still
  how a packed value is restricted to a weaker contract.
- Language: a lambda without a capture list captures a Copy parameter of
  the enclosing function by value, so `def make(n: int64)` can return
  `lambda value: value + n`. A parameter that is not Copy still needs `own`
  or a clone and reports `AU3002`.
- Compiler: a call through a closure kept in a class field or a list
  element is direct. The stored value keeps the closure's four words, and
  the call reaches them where the field or the list keeps them. A field
  call takes about 41 instructions on x86-64, and a `for` loop over a
  shared `list[Callable[...]]` takes about 40 per element. A call of a
  closure with mutable captures no longer asks the runtime for mutable
  sinks its caller never handed over.
- Fixed: a `for` loop over `mut` elements of a list of Mutable callables,
  `for tally in mut tallies: tally(1)`, was rejected by the MIR validator
  with "no authoritative callable contract". An element loan now carries
  the callable identities of its collection.
- Fixed: a nested list of callables whose rows differ in length, such as
  `[[first], [second, third]]`, was rejected by the MIR validator when a
  row was read. A shorter row no longer poisons the positions it lacks.

- C callbacks accept NUL-terminated UTF-8 text. Declare the parameter
  as `cstr` in the foreign signature and `str` in the named Aura
  function. A null pointer or invalid UTF-8 raises `AU4005`.

- FFI: an `extern "C"` class can hold a fixed-size C array. A field of
  type `array[T, N]` is laid out as `T name[N]`, where `T` is a scalar,
  another `extern "C"` class, or another array. In Aura code the field is
  a `list[T]`, and it must hold exactly `N` elements when the struct
  crosses, or the call fails with `AU4005`. A class with an array field is
  not a `copy class`.

- FFI: `extern "C" union Name:` declares a C union. In Aura it is a class
  that holds the union's bytes in `bytes: list[uint8]`. Each member is a
  read-only property, such as `event.key`, and has an associated function
  that builds a union from it, such as `Event.from_key(value)`. `Name()`
  is a union of zero bytes. A union crosses wherever an `extern "C"` class
  does. SDL's event loop can now be written in Aura.

- FFI: `ptr[Name]` and `mut ptr[Name]` pass a `list[Name]` of an
  `extern "C"` class as a C array of structs, such as `const Vector2 *`.
  The call copies the elements into the array and, for `mut`, back out of
  it.

- Fixed: on AArch64, a built program refused a foreign call whose struct
  argument did not fit the registers that were left. It now passes the
  struct on the stack as the C convention requires. raylib's `DrawModelEx`
  and `DrawTexturePro` are such calls.

- Fixed: a built program passed a struct of integers on the stack when
  more than eight floating-point arguments came before it, and a struct of
  floats when more than six integers did (eight on AArch64). C passes such
  a struct in registers, so the foreign function read the wrong values.
  The interpreter was not affected.

- Examples: `examples/packages/raylib` binds the raylib graphics library
  through FFI. A script in the package generates the binding from
  raylib's own API description, and it covers 587 of raylib 6.0's 600
  functions. Three programs use it: a brick game with keyboard and mouse
  input, a 3D scene with a camera and a model, and a picture drawn into
  an image and written to a PNG. The package's README says how to install
  raylib and run them.

- The `numbers` module supplies arbitrary-size `BigInt`, exact `Decimal` with explicit rounding, and two-component `Complex` arithmetic.

- The `collections` module adds `Deque`, `Heap`, `SortedMap` and `SortedSet`.
  Maps and sets support ordered iteration, floor, ceiling and half-open ranges.

- Language: byte strings. `b"GET /\r\n"` and `b'\x89PNG'` are literals of
  type `list[uint8]`. The body holds ASCII characters and escapes, and
  `\xHH` is one byte (ADR-0111).

- Language: `text[index]` reads one character of a `str` as a
  one-character string, and `text.char_at(index)` is the same call. A
  position counts Unicode scalar values, a negative one counts from the
  end, and one outside the string traps with `AU4003`. ASCII text is read
  in constant time. `text[0] = "x"` is now reported as `AU2003` with a
  hint (ADR-0111).

- Library: `bytes.encode(text, encoding)` and `bytes.decode(value,
  encoding)` convert text through UTF-8, UTF-8 with a byte-order mark,
  UTF-16, UTF-32, Latin-1, ASCII, and Windows-1252. They return a
  `Result` with the new `bytes.EncodingError`, which names an unknown
  encoding, the first invalid byte, or the first character that cannot be
  encoded (ADR-0111).

- Library: set algebra. `set[T]` has `union`, `intersection`,
  `difference`, `symmetric_difference`, `is_subset`, `is_superset`,
  `is_disjoint`, and `update`. Between two sets of one element type the
  operators `|`, `&`, `-`, and `^` are the first four, and `|=`, `&=`,
  `-=`, and `^=` assign the result back. A result keeps insertion order
  (ADR-0112).

- Library: `math` has 27 more functions and the constant `tau`. On
  `float64`: `sqrt`, `cbrt`, `asin`, `acos`, `atan`, `atan2`, `sinh`,
  `cosh`, `tanh`, `asinh`, `acosh`, `atanh`, `expm1`, `log1p`, `hypot`,
  `copysign`, `degrees`, `radians`, `is_nan`, `is_inf`, and `is_finite`.
  On `int64`, exact: `gcd`, `lcm`, `isqrt`, `factorial`, `comb`, and
  `perm`. A NaN argument gives NaN, an argument outside the domain traps
  with `AU4001`, and a result that does not fit traps with `AU4002`
  (ADR-0110).

- Editor: the VS Code grammar highlights byte strings and their escapes.

- The `sync` module adds `Mutex[T]`, `AtomicInt`, `AtomicBool`, and
  `Map[K, V]` for state shared between tasks. A `with` block around
  `mutex.lock()` gives its body a mutable view of the guarded value.

- `control.recover(function, arguments...)` returns the function's value in
  `Ok` or the diagnostic from a trapped call in `Err`. The call runs in the
  current task and cleans up its own scopes on failure.
- Recursive calls can continue past 256 frames. A call that exhausts the
  available stack traps with AU4005. Deep diagnostics record how many
  intervening calls were omitted.
- New builtin module `image`. It reads and writes PNG, JPEG, and PPM/PGM
  files into an `image.Image`, whose pixels are a `list[uint8]`.
  JPEG encoding averages colour across each 2 by 2 group of pixels.
  `image.read`, `image.decode`, `image.info`, `image.write`, and the
  `image.encode_*` functions return `Result` with an `image.Error`, and a
  damaged or oversized file is never a trap. An image can be resized,
  cropped, flipped, and converted between gray, RGB, and alpha forms.
  `to_array` and `to_planes` give `Array[float32]` values from 0 to 1 for
  `Tensor.from_array`. See the Image Module page of the Manual and
  section 20.6 of the book (ADR-0114).

- Fixed: a comprehension whose output or filter reads a list element by
  index and calls a method on it, such as
  `[ids[i].clone() for i in range(2)]`, failed with AU4001 "invalid MIR
  loan flow". The loop form always worked.
- Fixed: a list of numbers written inline as the byte argument of a
  method, such as `socket.send_bytes(address, [100, 105], timeout=1s)`,
  passed `aura check` and then stopped at run time with AU4001. The same
  applies to `write_bytes` on files, TCP streams, and process pipes, to
  `send_bytes` on a WebSocket, and to `respond_bytes`.
- Fixed: a static musl program gave an empty `sys.args()` where `/proc` is
  not mounted, as in a bare `chroot`. It now reads its arguments from its
  first stack when `/proc/self/cmdline` cannot be read.

- Documentation: the book has six new chapters on machine learning with
  the `tensor` module. They cover tensors and gradients, learning from
  data, neural networks, a transformer trained from scratch, running GPT-2
  from its published weights, and GPUs and PyTorch.

- Documentation: the book, the install guides, the Manual, and the README
  described the hosts and features of older releases in places. They said
  that Aura does not run natively on Windows, that there is no Linux arm64
  build, that `yield`, class properties, and HMAC are unavailable, and that
  Unix sockets and interpreter FFI need a Unix host. They now match 0.16.
  The Tensor Module page is in the Manual sidebar, and `llms.txt` lists the
  supported platforms page.

## VS Code extension 0.16.0 — 2026-11-15

- Bundles language server 0.16.0. The semantic interface version stays 20.
- `export "C" def` is highlighted as a function definition, and the
  outline lists an exported function when `aura lsp` cannot start.

## 0.16.0 — 2026-11-15 (technical preview)

Aura 0.16.0 adds GPU tensors, runs natively on Windows and on Linux on
arm64, builds programs for other Linux machines, and builds freestanding
objects for kernels and firmware. The new `tensor` module holds numbers
on a device, `Device.cpu()`, `Device.metal()` on a Mac, or
`Device.cuda()` on an NVIDIA GPU on Linux, and every operation means the
same on each. It has gradients with PyTorch's names, `tensor.Module`
models that the compiler can collect from a class's fields, the layers
of a transformer and of a convolutional network, the optimizers `SGD`
and `AdamW`, and safetensors files. On an NVIDIA A40, the eight programs
of [`benchmarks/tensor`](benchmarks/tensor/README.md) run level with or
ahead of PyTorch 2.8 on CUDA: training a small network takes 251 to 259
ms against 838 to 1,567, a transformer training run 318 to 334 ms
against 323 to 387, and GPT-2 sized inference 274 to 277 ms against 270
to 272. The CUDA device requires no particular CUDA version. It needs an
NVIDIA driver, NVRTC, and cuBLAS at run time, and it is tested with CUDA
13.2. CUDA 11 and 12 have the functions it calls but have not been run.
The Metal device has not been timed on the programs that train.
The release has an `x86_64-pc-windows-msvc` archive with a PowerShell
installer, `install.ps1`, and an `aarch64-unknown-linux-gnu` archive
that `install.sh` selects. `aura build --target` builds a program for
x86-64 or arm64 Linux, with glibc or as a fully static musl executable
that runs on Alpine and in empty containers, and each release carries a
target pack for each of the four targets. `aura build --freestanding`
writes one relocatable object that needs no runtime and no operating
system, for x86-64, AArch64, and RISC-V, with `export "C" def` for
functions that C calls and the new `mem` module for reads and writes at
an address and for atomics.
Measured against 0.15.0 on the Linux measurement host, the 34
cross-language programs run the same instructions (104.7 billion) and
take 12.1 seconds against 11.9, a difference the busy host accounts
for. Linux hello world is 1,135,576 bytes, against 1,117,088, because
every program now links the code that frees a tensor value.
The semantic interface stays 20, and the native cache format stays
`v10`.

- Packages for Homebrew, apt, and Chocolatey are built but not published
  yet, so no package manager installs this release. The release workflow
  builds a Debian package for x86-64 and arm64 and a Chocolatey package,
  installs each one, and attaches them to the GitHub Release. When Aura
  was installed by a package manager, `aura upgrade` prints that package
  manager's upgrade command and leaves its files alone.
- Aura runs natively on x86-64 Windows. `aura.exe` checks, formats and
  runs programs, and `aura build` writes a native `.exe` linked with the
  Microsoft linker from the Visual Studio C++ build tools. CI builds
  Aura and runs the runtime, compiler and command tests on a Windows
  runner, the release workflow publishes an `x86_64-pc-windows-msvc`
  archive, and `install.ps1` installs it.
- `net.connect_timeout` and the other connects with a deadline give each
  resolved address an equal share of the time that remains. A slow first
  address, such as the IPv6 loopback on Windows when the server listens
  on IPv4 only, no longer uses the whole timeout.
- On Windows, a timeout or wait too long for any host clock, such as
  `Duration.seconds(9223372036854775807)`, is rejected as invalid input
  as on Linux and macOS, and a damaged cached program is rebuilt.
- `aura build --target <name>` builds a program for another Linux
  machine from a Linux host: `x86_64-unknown-linux-gnu`,
  `aarch64-unknown-linux-gnu`, and the fully static
  `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl`, which run
  on Alpine and in empty containers. A musl build needs no musl compiler:
  it links the C library that ships with the runtime library. A target of
  another architecture links with `<arch>-linux-gnu-gcc` (ADR-0101).
  A musl program copies and compares memory with the runtime's own
  routines and runs within a tenth of the glibc build's time.
- Releases carry a target pack for each `aura build --target` target,
  `aura-<tag>-target-<target>.tar.gz`, with the runtime library and, for
  musl, the C library the link reads. `install.sh --target <target>`
  installs a pack and replaces the packs already installed, and
  `aura build --target` refuses a pack that another build of `aura` made.
- On Windows, a task that waits on a socket first polls it on its own
  worker thread for 50 microseconds before it hands the wait to the
  shared watcher thread. A reply that arrives in that time costs no
  thread wake-up, which speeds up request and reply traffic.
- Linux on arm64 is a supported host. CI builds Aura and runs the
  workspace tests on an arm64 Ubuntu 24.04 runner, the release workflow
  publishes an `aarch64-unknown-linux-gnu` archive, and the installer
  selects it.
- `aura build --freestanding -o kernel.o kernel.au` writes one
  relocatable object that needs no Aura runtime and no operating system,
  for kernels, firmware, and routines linked into C programs. `--target`
  picks `x86_64-unknown-none`, `aarch64-unknown-none`, or
  `riscv64gc-unknown-none-elf`. The program holds fixed-width numbers,
  `bool`, classes of those, and unions with `None`. A failed check calls
  `aura_trap`, which the program defines. `aura check --freestanding`
  reports anything else as `AU2052`. See the Freestanding Builds manual
  page.
- New `mem` module: `read_uint32(address)`, `write_uint32(address, value)`
  and the same for 8, 16, and 64 bits, `volatile_` forms for device
  registers, atomic load, store, swap, add, and compare-exchange for 32
  and 64 bits, and `fence()`. Each call is one instruction in native
  code. Importing it needs `allow_ffi = true`.
- `export "C" def name(...)` defines a function that C code calls by
  name. Parameters and the result are scalars, and a `mut` parameter is a
  C pointer.
- The CUDA device computes a layer norm or a softmax in one kernel: a
  block of threads reduces a lane and writes the result, where five
  kernels ran before. A lane of at most 256 elements takes one warp.
  The products of an attention write its merged heads in place. A matrix product whose operands wait on 32 or more
  operations starts that work on the GPU when it is made, so the GPU is
  busy while the program builds the rest of a pass. This holds while no
  work that records gradients waits. `AURA_TENSOR_EARLY_DEPTH` sets
  that depth, and `0` turns it off. The small numbers of an expression
  stay on the GPU between runs, and the device keeps freed buffers of up
  to a quarter of its memory for the next pass.
- `tensor.set_grad_enabled(false)` turns the recording of gradients off
  for the whole program, for a model that only predicts, and
  `tensor.set_grad_enabled(true)` turns it on again.
- Tensor work on a GPU is cut into fewer pieces. A tensor assigned to a
  parameter while its work still waits, such as the running statistics
  of a batch norm, runs with the next work on its device. The window
  indices of a convolution are kept between calls. A large, short piece
  of arithmetic that two or three steps read, such as the middle of a
  softmax or the input of a `gelu`, is computed by each reader and not
  written to memory.
- The `tensor` module has convolution layers: `Conv2d`, `BatchNorm2d`,
  `MaxPool2d`, `AvgPool2d` and `Flatten`, with the functions `conv2d`,
  `max_pool2d` and `avg_pool2d`. They have gradients and run on every
  device. `Module` has `train()` and `eval()`, which set the mode of a
  model's batch norms, and a `Collector` gathers the running statistics
  with `buffer`, so `state_dict()` saves them and no optimizer changes
  them.
- The `tensor` module has gradients, with PyTorch's names.
  `loss.backward()` adds to the `grad` of each `Parameter`, and an
  optimizer's `step()` runs the loss, the gradients and the new weights
  as one piece of GPU work and clears the gradients it used.
  `result.gradient(of)` gives a gradient as a value. A `Tensor` never
  changes and a `Parameter` does, and the compiler keeps the rule that
  the weights of a model not declared `mut` never change:
  `parameters()`, `step()` and `zero_grad()` take `mut self`, and a
  `Parameter` cannot be copied (ADR-0098).
- `tensor.Module` is the trait of a model, in the place of PyTorch's
  `nn.Module`. A model names its fields in `collect` and gets
  `parameters()`, `named_parameters()`, `state_dict()` and
  `load_state_dict()`. `tensor.Sequential` applies a list of layers, with
  `ReLU` and `GELU` as layers. The `mut` rule holds through all of them.
- `impl Module for Net` with no body asks the compiler to write
  `collect` from the class's fields: each `Parameter[float32]`, each
  module, and each list of modules. A field that holds weights in a
  shape it cannot walk is an error, `AU2046`, not a weight left out
  (ADR-0099).
- A default method of an imported trait can name private items of the
  trait's own module. It was checked and compiled in the importing
  module before, where those names did not resolve.
- A training loop on a CUDA device that slices a new batch each step no
  longer compiles new kernels for each batch. A training step of a deep
  network runs as one piece of GPU work: a chain of waiting operations
  was cut every 128 operations and is now cut every 8,192. Long chains
  of tensors are collected and freed without recursion.
- The CUDA device reuses the memory of a value inside one piece of work
  once nothing later reads it, copies the numbers of an expression to
  the device in one copy, and keeps freed memory for the next step.
- The CUDA device runs small elementwise kernels that do not read each
  other in one launch, writes a kept result from the kernel that already
  computes it, reads a transposed operand of a matrix product in place,
  and shares a long lane of any axis among threads in a reduction. A
  transformer training step went from 385 to 418 ms to 341 to 370 ms
  for 20 steps on an A40.
- `AURA_TENSOR_TRACE=1` writes to standard error each piece of CUDA
  work with the host time before it, its slowest actions, each read into
  host memory, and each operation that ran in host memory.
  `AURA_TENSOR_TRACE=2` writes one line for each and does not slow the
  run.
- New tensor operations: `slice`, `index_select`, `index_add`, `cat`,
  `expand`, `argmax`, `argmin`, `tanh`, `sigmoid`, `erf`, `gelu`,
  `softmax`, `log_softmax`, and `dim` and `keepdim` on the reductions.
  `rand`, `randn` and `dropout` make random numbers on the device, the
  same for a seed on every device.
- The `tensor` module has the layers of a transformer, written in Aura:
  `Linear`, `Embedding`, `LayerNorm`, `MultiheadAttention`,
  `scaled_dot_product_attention`, `cross_entropy`, and the optimizers
  `SGD` and `AdamW`.
- `tensor.MixtureOfExperts` is a layer of several networks and a gate
  that keeps each row's highest scoring experts. `one_hot`,
  `top_indices` and `top_mask` pick the largest elements of each lane.
- Fixed: a method of an imported class can name, in a local variable's
  type, a class of its own module that the importing program does not
  import.
- `tensor.save`, `weight_names`, `load_float32` and `load_int64` write
  and read safetensors files.
- New `tensor` module. `Tensor[T]` holds numbers on a device and computes
  there: `Device.cpu()` on every platform, `Device.metal()`, the GPU of a
  Mac, and `Device.cuda()`, an NVIDIA GPU on Linux. A program moves data in with `Tensor[float32].from_array(values,
  device)` and out with `to_array()`, and in between uses `+`, `-`, `*`,
  `/`, comparisons, `choose`, `sum`, `min`, `max`, `mean`, `matmul`,
  `reshape`, `transpose`, and the elementwise maths members, with the
  `Array` shape rules. Every operation means the same on every device:
  integers and masks are equal, and floats agree to a few units in the
  last place. A GPU device runs the whole expression behind a tensor as
  one piece of work when the program reads it: through MPSGraph on Metal,
  and as one generated kernel, compiled at run time, on CUDA. Metal has
  no `float64`, which is error `AU4007` there, never a silent narrowing. A program
  that does not import `tensor` loads no GPU framework (ADR-0097).
- Tensor operators take a number on either side: `x * 2.0`, `1 - x`. The
  number takes the tensor's dtype. `relu`, `clamp`, and `powf` are
  members.
- A program carries the Aura-source part of a builtin module only when
  it imports that module. A program that imported `json` carried the
  function names and frame descriptors of `regex`, `time`, `http`, and
  `simd` as well, which made its executable larger.
- Fixed: a generic implementation such as `impl[T] Scale[T] for float64`
  now satisfies the bound `Scale[int32]`. A type parameter that the
  implemented type does not fix takes the argument the bound names.
- Fixed: an associated call through a trait on a generic class with its
  type arguments written, such as `Box[float32].make(...)`, ran the
  implementation for another type argument when the trait was implemented
  for several, and failed to build with `AU4001` when the class was
  imported from another module.

## VS Code extension 0.15.0 — 2026-11-12

- Bundles language server 0.15.0. The semantic interface version stays 20.
- Completion, hover, go to definition, references, and signature help
  work on a method call on a trait object, and `dyn` is highlighted
  before a trait name.
- Completion no longer offers the private fields and methods of a class
  from another module.
- Commands run as structured tasks, PowerShell arguments are quoted
  literally, a bare `aura` is never run from the workspace directory, and
  a newer save cancels a running `aura verify`.

## 0.15.0 — 2026-11-12 (technical preview)

Aura 0.15.0 finishes trait objects and FFI v1, adds streaming I/O with
four standard library modules, and makes numeric code fast with SIMD and
a larger `Array`. Trait objects gain `value as dyn Trait`, `match` on the
held type, and `Transfer` traits for tasks and queues, and a call on one
costs 34 instructions against 12 for Rust's `Box<dyn Trait>`, down from
about 4,600. The three known trait object issues of 0.14.0 are fixed. FFI
passes C strings, out-parameters, arrays, structs by value, and
callbacks, and releases opaque handles with a `drop` function, so
`examples/packages/sqlite_notes` binds the system SQLite library. Files
are read in lines and chunks in constant memory. The new `http` module is
a streaming HTTP client, and `regex`, `time`, and `gzip` join it, with a
reference streaming agent in `examples/agents/streaming_agent`. The new
`simd` module has float and checked `int64` lane values, counted loops
over lists of numbers run at the speed of the same loops in Rust, Array
kernels use AVX2 where the CPU has it, and `--target-cpu` compiles a
program for a named CPU. Arrays gain slices with steps on every axis,
`reshape`, `transpose`, slice assignment, broadcasting, axis reductions,
masks, elementwise math, batched `matmul`, and element access in place,
and views share storage instead of copying. A method call on a list
element costs 26 to 92 instructions instead of about 2,800.
`aura verify` reads the contracts of imported modules and checks
contracts on `extern "C"` functions at run time, and the findings of the
2026-11-10 security review are fixed. Measured against 0.14.0 on the Linux measurement host, the 30
programs of the [cross-language suite](benchmarks/cross_language/README.md)
that both build run 4.2% fewer instructions and take 12.3 seconds instead
of 12.7, `nbody` takes 34 ms instead of 84, and the median program takes
2.9 times Rust's time, down from 3.1. The four new programs are all
faster than Python, and all 34 take 15.6 seconds against Python's 56.1. Breaking:
`net.http_request_text`, `net.http_request_bytes`, their `_timeout`
forms, and `net.HttpResponse` are removed in favour of the `http` module.
`array[start:end]` shares the source's elements instead of copying them,
and two Array operands whose shapes broadcast give a result instead of
`AU4007`; programs print the same results. A `for` invariant that does
not read the loop target is also checked when the loop runs out, so a
program whose invariant fails only then now stops with `AU4009`. Git
dependencies accept only `https://`, `ssh://`, `git@host:path`, and local
paths. Linux hello world shrinks from 1,162,576 to 1,117,088
bytes. The semantic interface stays 20, and the native cache
format stays `v10`.

- Children started together in a `TaskGroup` reach idle workers sooner
  on Linux. An idle worker waits 20 microseconds for a new child to
  become available to it, and the Linux poller rounded that wait up to a
  millisecond, so the second child of a pair started about a millisecond
  late. The worker now spins through waits shorter than half a
  millisecond. Twenty rounds of two 3 ms children take 63 ms where they
  took 81 ms, against 56 ms for one child. Twenty rounds of four 0.6 ms
  children take 20 ms where they took 36 ms.
- Arrays: an index takes a coordinate or a slice on each axis, with steps:
  `grid[1, :]`, `grid[:, 2]`, `grid[::2, 1:3]`, `grid[::-1]`. An index
  with a slice has type `Array[T]`. Bounds follow the list rules and never
  clamp.
- Arrays: `reshape(shape)`, `flatten()`, `transpose()`, and
  `permute(axes)`. One `reshape` dimension may be `-1`.
- Arrays: slice assignment. `grid[0, :] = 1`, `grid[:, 3] = column`, and
  `grid[1:, :2] += 0.5` write every selected element. The value may read
  the Array it is assigned into, so `values[1:] = values[:-1]` shifts the
  elements. Slice assignment to a list or `str` is still `AU2005`.
- Arrays share storage. `clone()`, slices, `reshape`, `transpose`, and
  `permute` no longer copy elements, and cost the same for any element
  count. An Array is still a value: a write to an Array that shares its
  elements copies them first, so no Array sees a write made through
  another. `clone()` of a slice copies only the slice (ADR-0088).
- Changed: `array[start:end]` shares the source's elements instead of
  copying the rows. Programs print the same results. A stepped slice of
  an Array, `array[::2]`, is accepted instead of `AU2003`.
- `aura fmt` keeps the space after a comma before a slice colon:
  `grid[1, :]`.
- Arrays: a built program reads and writes `grid[i, j]` in place. An
  index of one to four integer coordinates on a numeric Array checks each
  coordinate and touches the element where it lies. A write runs in place
  while no other Array shares the buffer. These accesses called the
  runtime before, and now run about as fast as list element access
  (ADR-0091). A loop whose only uses of an Array are element accesses
  and `len()` checks the Array once at its entry.
- Arrays: `choose` and a mask's `count` run several elements at a time.
- FFI: an `extern "C"` parameter of type `Array[T]` or `mut Array[T]`
  passes a pointer to the Array's elements, with no copy for a row-major
  Array.
- `simd`: each lane class has `load_array` and `store_array` for a rank-1
  Array.
- Arrays: `matmul` multiplies stacks of matrices. The last two dimensions
  are the matrix and the leading dimensions are a batch that broadcasts:
  `[.., n, k]` by `[.., k, m]` gives `[.., n, m]`. Each product gives the
  bits of the two-dimensional `matmul` (ADR-0090).
- Arrays broadcast. Two Arrays of one dtype combine when their shapes,
  aligned at the last axis, are equal or one along each axis:
  `grid + row`, `grid - grid.mean(0)`, `column * row`. Shapes that do not
  broadcast are still `AU4007`. Dtypes are never promoted (ADR-0089).
- Arrays: `sum`, `min`, `max`, `mean`, `fast_sum`, and `fast_mean` take an
  axis and return an Array with that axis removed: `grid.sum(0)`,
  `grid.mean(-1)`.
- Arrays: elementwise members `abs`, `minimum`, `maximum`, and for
  `float64` `sqrt`, `exp`, `log`, `log2`, `log10`, `sin`, `cos`, `tan`,
  `pow`, `floor`, `ceil`, and `trunc`. Each follows the scalar function,
  and a fault names the flat index of the element.
- Arrays: `array as Array[T]` converts every element as the scalar cast
  does, and `to_float()` converts an integer Array to `float64`.
- Arrays: `Array[bool]` is a dtype. `less`, `less_equal`, `greater`,
  `greater_equal`, `equal`, and `not_equal` return a mask. A mask has
  `any`, `all`, `count`, `logical_and`, `logical_or`, `logical_not`, and
  `choose(when_true, when_false)`. `==` on Arrays is still an error.
- Arrays: arithmetic reads views where they lie, `grid[:, j] *= 2.0`
  updates the selected elements in place, and `(a + b) * 0.5` reuses the
  buffer of its temporary.
- Changed: two Array operands whose shapes broadcast give a result
  instead of `AU4007`.

- New `simd` module with lane values that hold several floats and work on
  all of them at once: `F64x2`, `F64x4`, `F32x4`, and `F32x8`, with
  `splat`, `load`, `store`, `+`, `-`, `*`, `/`, unary `-`, `min`, `max`,
  `abs`, `sqrt`, `mul_add`, `sum`, and `to_list`. Native code keeps the
  lanes in vector registers. Every result is defined lane by lane, so it
  is the same on every CPU and under `aura run`. A dot product with
  `F64x4` runs about three times as fast as the scalar loop.
- `for i in range(start, stop, step)` with a positive integer literal
  step now counts on plain integers in both backends and qualifies for
  the counted loop check below. It was about a thousand times slower.
- A float `sqrt` is one instruction in native code instead of a call.
- Fixed: `public copy class Name:` at the top of a module was a syntax
  error, because `public copy` was read as the start of a constant.
- Native code runs a counted loop over a list of numbers, such as
  `for i in range(len(xs)): ys[i] = a * xs[i] + ys[i]`, with one range
  check where the loop starts instead of one per element, and LLVM
  vectorizes it. Indexes a constant away from the counter, `while` loops
  with a constant step, and `mut` list parameters qualify. Five such loops
  in `benchmarks/simd` now run at the speed of the same loops in Rust. An
  index out of range still stops at the access that reaches it.
- A float `matmul` of two matrices is faster and gives the same bits as
  before. On a CPU with AVX2 it keeps its running sums in registers, and a
  large product runs on several threads. 2,000 products of 64 by 64
  matrices take 41 ms where they took 108, and a 512 by 512 product takes
  a seventh of the time on four cores. `AURA_ARRAY_THREADS` sets the most
  threads a product may use.
- Arrays: `left.dot(right)` is the inner product of two Arrays of the same
  shape, and `left.matmul(right)` is the matrix product of `[n, k]` with
  `[k, m]` or `[k]`, or of `[k]` with `[k, m]`. Integer products are
  checked and report `AU4002`. `matmul` gives the bits of the plain
  three-loop program.
- Arrays: `fast_sum()` and `fast_mean()` add in a fixed order built for
  wide registers, about four times faster than `sum()` on one million
  `float64` elements. The order is the same on every CPU, so the result is
  reproducible. It can differ from `sum()` in the last digits.
- Array kernels use 256-bit AVX2 instructions on an x86-64 CPU that has
  them, chosen when the program starts, with no build option. Results are
  the same at every width. `AURA_ARRAY_KERNELS=baseline` turns the wide
  copies off. A float `min` and `max` now compare many elements at once,
  and order `-0.0` below `0.0`.
- The `simd` module has `int64` lane values `I64x2` and `I64x4`, with
  `splat`, `load`, `store`, `+`, `-`, `*`, unary `-`, `min`, `max`, `abs`,
  `sum`, and `to_list`. Every lane is checked: an overflow stops the
  program with `AU4002` and names the value, as the scalar operation
  does. On a build for AVX2 (`--target-cpu x86-64-v3` or `native`) one
  test covers all lanes of a sum or difference, and an `I64x4` sum takes
  under half the time of the plain loop.
- A `for` loop over `range(start, stop, step)` with a literal step tests
  its bound once in each iteration, and a lane load or store adds two
  conditions to the loop's entry whatever its lane count. The lane
  kernels of `benchmarks/simd` run up to twice as fast as before on a
  baseline build.
- `aura build --target-cpu <name>` and `aura run --target-cpu <name>`
  compile the program for `generic` (the default), `native`, or on x86-64
  `x86-64-v2`, `x86-64-v3`, or `x86-64-v4`. `AURA_TARGET_CPU` sets it
  when the option is absent.
- A call of a small method that changes its receiver is now inlined. A
  method with a `mut self` receiver or a `mut` parameter that calls
  nothing and works on numbers, such as `def bump(mut self, by: int64):
  self.count += by`, used to keep a stack-trace record on every call,
  which cost about 30 instructions and kept the call from being inlined.
  It no longer does for a direct call, and a trap inside it still names
  it in the call chain. The same holds for a method that only reads
  number fields of a class with `str` or list fields, such as a getter.
  `items[i].bump(2)` on a list element costs 34 instructions for a class
  with a `str` field (94 before, 2.8 times Rust) and 26 for a class of
  numbers (64 before, 1.6 times Rust).
- The `time` and `regex` modules call the runtime with integer arguments
  as plain words and get a `bool` or an integer back as one word, instead
  of boxing each integer into an argument buffer. `date_time` goes from
  0.77 s to 0.34 s, 1.9 times Rust's `chrono`, and `regex_scan` from 1.19 s
  to 0.83 s, 3.0 times Rust's `regex`.
- A loop that reads a file one line at a time with
  `try file.read_line()` is more than twice as fast in a compiled
  program. Reading 2 million lines (96 MB) takes 155 ms, where Python's
  `for line in file` takes 250 ms and Rust's `BufRead::lines` 90 ms. It
  took 400 ms before. The line reaches the program with no `Result` or
  boxed `str | None` built around it. On Linux, `read_line` and
  `read_lines` take bytes the operating system already holds in memory
  on the calling thread, so the task does not park for them. A read that
  would wait for a disk still goes to the blocking pool.
- New example package `examples/agents/streaming_agent`, the reference
  streaming agent. It sends a conversation to the Claude Messages API with
  the `http` module, prints the reply as it arrives, runs the tool the
  model calls, and sends the result back. With no `ANTHROPIC_API_KEY` it
  runs against a loopback stand-in for the API, and both backends match
  its pinned output.
- New `http` module, the HTTP client. `http.get(url)`, `http.post(...)`,
  `http.request(...)`, and `http.request_bytes(...)` return an
  `http.Response` as soon as the status and headers arrive. The body is
  read whole with `text()` and `bytes()`, or in pieces with `read_chunk`,
  `read_line`, `read_lines`, and `read_event` for server-sent events, so
  a long download or a streamed model reply never has to fit in memory.
  The client follows redirects, keeps connections for reuse, decodes gzip
  and deflate bodies, and takes its settings (`timeout`, `read_timeout`,
  `max_redirects`, `decompress`, `keep_alive`, `ca_file`) as fields of
  `http.Client`. The 34th
  [cross-language program](benchmarks/cross_language/README.md),
  `http_stream`, reads 400,000 streamed lines, 100,000 events, and 4,000
  small replies over one connection in 1.19 s, where Python's
  `http.client` takes 5.78 s and a hand-written Rust client 0.61 s. See
  the [HTTP Module](docs/manual/http.md).
- Breaking: `net.http_request_text`, `net.http_request_text_timeout`,
  `net.http_request_bytes`, `net.http_request_bytes_timeout`, and
  `net.HttpResponse` are removed. Use the `http` module. A response's
  `status`, `reason`, and `url` are fields, its header names are in lower
  case, and the 16 MiB limit on a whole response is gone.
- Fixed: an `is None` or `is not None` test on a call result in a
  condition, such as `if text.find("x") is None:`, always took the
  not-`None` branch on both backends. The test reads the result. A test
  on a variable or a field was not affected.
- Fixed: `with` rejected a context manager whose class is declared in
  another module (`AU2017`).
- Fixed: editor completion offered the private fields and methods of a
  class from another module.
- New `time` module: `time.now()`, `time.utc(...)`, `time.from_unix(...)`,
  and `time.parse_rfc3339(...)` return a `time.DateTime`, an instant with
  the UTC offset its calendar fields are read at. It has field methods,
  exact arithmetic with `Duration`, `to_offset` and `to_local`, RFC 3339
  text, and `format` and `parse` with `%` directives. `time.monotonic()`
  measures intervals. The 33rd
  [cross-language program](benchmarks/cross_language/README.md),
  `date_time`, takes 0.34 s for 200,000 instants where Python's `datetime`
  takes 4.0 s and Rust's `chrono` 0.18 s. See the
  [Time Module](docs/manual/time.md).
- Fixed: `public copy class Name:` was read as a module constant named
  `copy` and reported `AU1101`.
- New `regex` module: `regex.compile(pattern)` returns a `regex.Regex`
  that tests, finds, captures, replaces, and splits. Every search runs in
  time linear in the text, positions count Unicode scalar values as `str`
  indexes do, and a pattern that does not compile is a
  `regex.Error.Invalid` value. The 32nd
  [cross-language program](benchmarks/cross_language/README.md),
  `regex_scan`, runs five patterns over 200,000 log lines: Aura 0.83 s,
  Python 1.55 s, Rust 0.27 s. See the [Regex Module](docs/manual/regex.md).
- Fixed the two regressions the 0.14.0 release measured against 0.13.0.
  - A hello world executable is 68 KB smaller: 1,167,304 bytes before and
    1,098,640 now, against 1,080,264 on 0.13.0. `print` no longer links
    the list and dict code that turns a parsed `json.Value` into values.
  - Fifteen of the 30 cross-language programs executed 2 to 6% more
    instructions on 0.14.0. The 30 programs now execute 76,843M
    instructions, against 79,828M on 0.14.0 and 79,994M on 0.13.0. A new
    list no longer looks its element type up by name, a dict read tests
    its storage form once, freeing a value is one inlined path again, and
    a function with one call is inlined again when its loop has two
    copies. Four programs stay 1 to 2% above 0.13.0, where they pay for
    the smaller value header and the JSON tape that 0.14.0 added.

- A method call on a list element no longer takes the element out of the
  list and puts it back. A `mut self` call by index (`items[i].bump(1)`), a
  shared call by index (`items[i].get()`), any call in
  `for item in mut items:`, and `item.count += 1` in such a loop cost 2,300
  to 2,800 instructions each. They now cost 36 for a class of numbers and 92
  for a class with a `str` field, with the method inlined, and a field
  update in the loop costs 16 and 37. This covers a class's own methods,
  trait methods, and `list[dyn Trait]` elements. `for item in items:
  item.get()` on a class with a `str` field no longer clones each element
  (1,615 instructions down to 46). The first pass over a list still pays
  the old cost for about one element in eight while the list settles how
  it stores its elements.
- A `for` invariant that does not read the loop target is now checked
  before the loop asks for each element, as a `while` invariant is: on
  entry, after every iteration, and when the loop runs out. It holds after
  the loop, so `aura verify` proves an `ensures` that relies on it, as in
  `for value in values: invariant total >= 0`. Before, such an invariant was
  checked only at the start of each iteration, the verifier learned nothing
  from it after the loop, and it reported a counterexample for the
  `ensures`. A program whose invariant fails only after the last iteration,
  or on entry to a loop that runs no iteration, now stops with `AU4009`.
  An invariant that reads the loop target is checked as before.
- An `impl` for a union type, such as `impl Named for int64 | None:`, now
  works for direct calls on a value of that type on both backends. Before,
  the checker accepted it and the program failed with `AU4001` or did not
  build. Such an `impl` does not make the union satisfy a trait bound or
  convert to a trait object.
- Fixed programs the checker accepted that then failed with `AU4001` under
  `aura run` and did not build:
  - a lambda that calls a method on an element of a captured list, as in
    `lambda: items[0].area()`;
  - a local bound to a name a shared `match` binds, as in
    `case Square as square:` then `other = square`, or
    `case Shape.Named(name):` then `label = name`;
  - a local bound to another local that shares a borrowed value, as in
    `first = param` then `second = first`.
- Fixed an explicit type argument that names the enclosing function's type
  parameter, as in `apply(run_one[T], job)` inside `def outer[T: Job]`.
  Under `aura run` the call failed with "type `T` has no MIR implementation";
  the built program was already right.
- Fixed a generic bound written through an import alias, as in
  `def show[T: sh.Named](value: T)` after `import shapes as sh`. A method
  call on such a value failed with "requires an authoritative trait
  identity"; the module's own name, `shapes.Named`, already worked.
- Trait objects: `value as dyn Trait` names the conversion where no
  annotation supplies the type, as in `[Echo() as dyn Tool, Counter()]`.
  `dyn Iterator[T]` is a `for` source and satisfies an `Iterator[T]` bound,
  so one function can return any of several iterator types. A union value
  converts when every member implements the trait.
- `match` on a trait object selects on the type it holds with
  `case Type as name:` arms and a final `case _:`, under a bare `match`,
  `match mut`, and `match own`. A match without the catch-all, or with an
  arm whose type does not implement the trait, reports `AU2013`.
- Trait objects in tasks. `Transfer` is now a prelude trait that names the
  property the compiler derives. `trait Job: Transfer:` admits only Transfer
  types, so `dyn Job` may be a task argument, a task result, and a `Queue`
  payload, alone or inside a list, a dictionary, a tuple, a union, or a
  class. An `impl` of such a trait for a type that is not Transfer reports
  `AU3008` and names the field. `T: Transfer` is a bound, so a generic
  function may send a `T` to a task or a queue, and
  `impl[T: Transfer] Job for Box[T]:` states the same for a generic type.
  `dyn Transfer` holds a value of any Transfer type. `impl Transfer for T:`
  is refused: a type is Transfer when every part of it is.
- A method call on a trait object is fast. A `for` loop over a
  `list[dyn Trait]` lends each element instead of copying it, and the call
  picks its implementation from a type number in the value's box. One call
  costs 34 instructions against 12 for Rust's `Box<dyn Trait>`, down from
  about 4,600, and runs about 5 times faster than the same loop in Python.
- `aura verify` follows a trait object the function made from a value of a
  known type: a call on it relies on that type's own contract, and a `match`
  type arm on it is decided. A trait object the function receives still
  gives the trait method's contract.
- Editor: completion, hover, go to definition, references, and signature
  help work on a method call on a trait object, and `dyn` is highlighted
  before a trait name.
- The book has a new section 10.5, "Trait objects".
- Fixed: a trait object dispatches on the exact type it holds. A `float32`
  and a `float64` that both implement the trait no longer run each other's
  method, `Cell[float32]` no longer runs the method of `Cell[float64]` on
  `aura run`, and a method call on a trait object that holds a value of a
  generic enum no longer fails on `aura run`. These were the three known
  issues of 0.14.0.
- Fixed: an element of a list of trait objects can be passed to a `mut`
  parameter, as in `widen(shapes[0])`.
- `fs.File` reads a file in pieces: `read_lines(max_lines)` returns the
  next batch of lines, `read_line()` the next line, and
  `read_chunk(max_bytes)` the next bytes. A file larger than the 256 MiB
  whole-read cap can now be read, and any file can be read in constant
  memory. Reading 2 million lines in batches of 1,024 takes about 300 ms,
  where Python's `for line in file` takes 340 to 400 ms. See the
  [Filesystem Module](docs/manual/filesystem.md#reading-a-file-in-pieces).
- New `gzip` module: `gzip.compress(data, level=6)` and
  `gzip.decompress(data, max_bytes=...)`, which stops at the limit and
  returns `gzip.Error.OutputTooLarge` instead of expanding a small input
  without bound. See the [Gzip Module](docs/manual/gzip.md).
- `bytes.hmac_sha256(key, message)` computes HMAC-SHA256, and
  `bytes.constant_time_eq(left, right)` compares two signatures without
  leaking where they differ.
- A 31st [cross-language program](benchmarks/cross_language/README.md),
  `stream_io`, reads a log in line batches and 64 KiB chunks with gzip and
  HMAC on each chunk: Aura 766 ms, Python 938 ms, Rust 430 ms.
- FFI passes C strings. A `cstr` parameter takes a `str` and passes
  NUL-terminated text, and a `cstr` result is copied into a `str`.
  `cstr | None` is a pointer that may be null, in both directions.
- FFI passes out-parameters. A `mut` scalar parameter such as
  `exponent: mut int32` passes a pointer, and the variable holds what the
  C function stored when the call returns.
- `Handle | None` is a parameter type as well as a result type, and
  `out: mut Handle | None` passes a pointer to a pointer, as
  `sqlite3_open` takes. A `mut` scalar in an extern declaration was
  `AU3004` before, and a `Handle | None` parameter was `AU2010`.
- FFI passes lists of numbers as C arrays. A `ptr[float64]` parameter takes
  a `list[float64]` and passes a pointer to its first element, with no
  length and no copy. `mut ptr[T]` lets the C function write the elements.
  `T` is any fixed-width scalar.
- FFI passes C structs. `extern "C" class Name:` declares a struct of
  scalars and other such classes, laid out as C lays it out. A `Name`
  parameter or result crosses by value, in registers or in memory as the
  C calling convention says, and `mut Name` passes a pointer the function
  can write through. In Aura code the class is an ordinary `copy class`.
- FFI passes callbacks. An extern parameter with a function type, such as
  `compare: def(a: mut int32, b: mut int32) -> int32`, takes the name of a
  top-level Aura function, and the C function calls it. Callback
  parameters and results are scalars, and `mut T` is a pointer to one. A
  failure in a callback fails the foreign call once the C function
  returns. Closures cannot be callbacks.
- FFI releases opaque handles. `extern "C" opaque class Database drop
  sqlite3_close` names the C function that releases a handle, and Aura
  calls it once when the program lets go of a handle it still owns: at
  the end of a scope, on reassignment, or when a list or class instance
  that holds it is dropped. Passing the handle to an `own` parameter
  still closes it by hand.
- `examples/packages/sqlite_notes` binds the system SQLite library.
- `aura verify` finds the trusted contract of an extern function that has
  a `symbol` clause. It looked the contract up by the C symbol, so the
  contract was ignored.
- Security and soundness fixes from the 2026-11-10 review.
  - `aura verify` now reads the contracts, class invariants, `spec def`
    functions, and `lemma def` functions of imported modules, proves an
    imported lemma's body before relying on it, and checks that a default
    argument is well-defined.
  - A contract on an `extern "C"` function is checked when the program
    runs: a broken `requires` or `ensures` stops it with `AU4009`, and
    `--remove-proved-checks` keeps these checks (ADR-0084).
  - A union of two classes or enums with the same name from different
    modules, such as `alpha.Item | Item`, selects the right member.
  - A generator left waiting when a `for` loop ends early is closed at that
    point on `aura run` too, so its `with` exits run before the code after
    the loop and a trap in one stops the program.
  - A recursive `spec def` verifies for concrete arguments and for calls
    that recurse at most eight levels; deeper calls report the limit.
  - Git dependencies accept only `https://`, `ssh://`, `git@host:path`, and
    local paths, never materialize symlinks, and a package's `src` must stay
    inside the package. `--offline` and `AURA_OFFLINE=1` forbid network git
    access, and the editor runs the compiler offline.
  - `library_paths` entries may not contain `..`, a dependency's must stay
    inside the dependency, and `aura build --no-rpath` leaves them out of
    the binary's run-time search path.
  - `aura run` stages a freshly built program in a private directory, loads
    foreign libraries privately, and refuses a foreign symbol that resolves
    into `aura` itself (ADR-0084).
  - An HTTP method must be a token and a response status must be 100 to 999;
    TLS `read_line` and `read_exact` have the size limits TCP streams have.
  - `aura upgrade` and `install.sh` download over HTTPS only.
  - The VS Code extension runs commands as structured tasks, quotes
    PowerShell arguments literally, and never runs a bare `aura` from the
    workspace directory; a newer save cancels a running `aura verify`.

## VS Code extension 0.14.0 — 2026-11-10

- Bundles language server 0.14.0. The semantic interface version stays 20.

## 0.14.0 — 2026-11-10 (technical preview)

Aura 0.14.0 adds trait objects, makes JSON documents compact, and finishes
the iterator and verification work that 0.13.0 began. `dyn Trait` is the
type of a value of any type that implements a trait, so a `list[dyn Tool]`
holds an open set of types, and a method call runs the implementation of
the type the value holds. This is the first step of trait objects: `match`
on the held type, `value as dyn Trait`, trait objects in tasks, and the
work on dispatch speed are not in this release, and three known issues
are listed below. A parsed JSON document, and
a `json.Value` literal spelled whole, is now one flat block of memory that
`match`, key lookups, and `json.dumps` read in place, so the two JSON
programs of the
[cross-language suite](benchmarks/cross_language/README.md) are faster than
Python for the first time: `docdb` takes 309 ms instead of 977, against
Python's 554, and `json_roundtrip` 287 ms instead of 673, against Python's
415. Measured against 0.13.0 on the Linux measurement host, the 30
programs take 11.3 seconds instead of 13.1 and run the same number of
instructions, and the median program takes 3.2 times Rust's time, down
from 3.5. Every `list[T]` implements `iter.IntoIterator[T]`, and classes,
enums, implementations, and supertraits can name traits with associated
types. `aura verify` models `dict.get` and `dict.remove`, follows
contracts on callable fields and results, proves float division and `sqrt`
bounds in milliseconds, and rejects false float claims in about 0.1 s. It
also fixes a soundness bug: a false `float32` claim could be reported as
proved. The first step of FFI v1 is in: a package links native libraries
from its manifest, and a built program calls a C function directly, in
under a nanosecond for scalars instead of about 380. Struct arguments,
callbacks, and C strings are not in this release, and neither is the
streaming I/O work now under way. Breaking: a program
that wrote its own `impl IntoIterator[...] for list[...]` now gets a
duplicate-impl error and can delete that implementation, and a foreign
symbol that no library defines is a link error from `aura build` instead
of `AU4005` at the call. Linux hello world grows from 1,080,264 to about
1,163,000 bytes. The semantic interface stays 20, and the native cache
format stays `v10`.

- Trait objects. `dyn Trait` is the type of a value of any type that
  implements `Trait`, so `list[dyn Tool]` holds values of many types and a
  function can return `dyn Tool` without naming one. A value converts where
  the trait object type is expected: a typed binding, an argument, a
  `return`, a field, an element of a typed collection. A method call runs
  the implementation of the type the value holds, on both backends, and
  supertrait methods are callable too. A `dyn Tool` converts to `dyn Named`
  when `Named` is a supertrait, and satisfies a `T: Tool` bound. A trait
  object is owned and never copied: it has no `clone()` and no `==`, and
  `tools[i].run()` borrows the element in place. A method that takes no
  `self`, has type parameters, or names `Self` in its signature is not
  callable on a trait object (`AU2051`). A bare trait name used as a type
  reports `AU2050`. `match` on the held type, `value as dyn Trait`, and
  trait objects in tasks come next.
- Known issues in trait objects, to be fixed in the next release. Under
  `aura run`, a method call on a trait object that holds a generic enum
  value, such as `Maybe[int64]`, fails with "type `Maybe` has no MIR
  implementation"; a built program is not affected. When both `float32`
  and `float64` implement the trait, a held float can run the other
  width's implementation, and under `aura run` a held `Box[float32]` can
  run the implementation for `Box[float64]`.
- A parsed JSON document is kept as one flat tape instead of a box for
  every value, a dict for every object, and a list for every array. A
  `match` on a `json.Value` tests the node's tag, `Int`, `Float`, and
  `Bool` payloads are read from the node, key lookups and `len` read the
  tape, and `json.dumps` writes from it. A dict or list is built from the
  tape only when the program first changes it or reads it as a value.
- A `json.Value.Array` or `json.Value.Object` literal whose parts are all
  spelled where it is built is made as one tape too. A document database
  of 50,000 such documents peaks at 66 MB instead of 163 MB.
- A field of a JSON object that is only looked up, matched, or passed to
  `json.as_int`, `json.as_float`, `json.as_bool`, `json.is_null`, or
  `json.dumps` is read where it lies, with no copy.
- Runtime values are 64 bytes instead of 96, and a box header is smaller,
  so lists and dictionaries of boxed values use less memory.
- A loop over a list of class instances reads the list's length and
  storage once instead of on every element read. On the operation probes,
  reading a field of a class held in a list takes 1.4 times Rust's
  instructions and writing one 2.6 times, down from about 15 and 4 times.
- A loop that appends scalars to a list held in a dictionary entry, as in
  `index[key].append(n)`, finds the entry once instead of on every append.
- An enum type parameter can be bounded by a trait with associated types,
  as in `enum Source[T, S: IntoIterator[T]]`. Constructing a variant infers
  `S.Iter`, and a `T` named only by the bound, from the implementation for
  `S`.
- A trait can name a trait with associated types as a supertrait, as in
  `trait Bag[T]: IntoIterator[T]`. `Bag` inherits `Iter`, a bound
  `B: Bag[str]` names `B.Iter`, and a `for` loop takes a `B` value. An
  implementation of `Bag` leaves out `type Iter`: it comes from the type's
  implementation of `IntoIterator`. Both forms reported `AU2002` before.
- A `for` loop takes a value whose type parameter is bounded by a subtrait
  of `Iterator[T]` or `IntoIterator[T]`.
- Fixed: a bound by an imported trait did not reach the methods of its
  supertrait unless the module imported the supertrait too.
- Fixed: a local annotated with a bound's associated type, as in
  `items: S.Iter = source.into_iter()`, stopped the build with `AU4001`.
- `aura verify` tries a check that reads float arithmetic with sample
  values for the function's float parameters before the exact search. A
  false claim that many inputs break, such as `a / 3.0 * 3.0 == a` or
  `a.sqrt() * a.sqrt() == a`, now fails in about 0.1 s with a
  counterexample. Before, it took 2 to 11 s or ended as `AU5102`.
- Counterexamples print very large and very small floats with an
  exponent, as `5e-324`.
- Every `list[T]` implements `iter.IntoIterator[T]`, so a function bounded
  by `S: IntoIterator[T]` takes a list. `into_iter()` consumes the list and
  returns an `iter.ListIter[T]`. Loops written directly over a list still
  read it in place. A program that wrote its own
  `impl IntoIterator[...] for list[...]` now gets a duplicate-impl error
  and can delete that implementation.
- Fixed: a generic implementation or bound from another module rejected
  the caller's own classes as type arguments, as in
  `def total[I: Iterator[Box]]` called with a `Generator[Box]`, or
  `type Iter = Generator[Box]` in an `IntoIterator[Box]` implementation.
- Fixed: a call through a module name, such as `util.keep(items)`, lost a
  type parameter that only a bound names, and the build stopped with
  `AU4001`.
- Fixed: `enumerate`, `zip`, and comprehensions over a list, set, `Span`,
  `Range`, or `Queue` keep their builtin loop when the program also gives
  that type an `IntoIterator` implementation.
- FFI links native libraries. A package names them in its manifest, as in
  `[ffi] libraries = ["sqlite3"]`, with `library_paths`, `frameworks`, and
  `[ffi.linux]` and `[ffi.macos]` tables for one host. `aura build` passes
  them to the linker and `aura run --backend mir` loads them.
- A built program calls a foreign function directly, as C code does. A
  scalar call that took about 380 ns takes under 1 ns, and a `str` or
  `list[uint8]` argument adds a few nanoseconds. A symbol no library
  defines is now a link error from `aura build` instead of `AU4005` at the
  call. `aura run` still reports `AU4005`.
- An extern function can name its C symbol:
  `extern "C" def c_abs(x: int32) -> int32 symbol "abs"`.
- A class or `impl` type parameter can be bounded by a trait with
  associated types, as in `class Pipe[T, S: IntoIterator[T]]` or
  `impl[S: IntoIterator[int64]] Total for Holder[S]`. Methods can name
  `S.Iter`; constructing the class, calling a method, or matching the impl
  infers it (and a `T` named only by the bound) from the implementation
  for `S`.
- `aura verify` models `dict.get` and `dict.remove` as lookups of the
  modeled dict: `Found` with the stored value when the key is there, else
  `Missing`, and `remove` takes the key out.
- A class field or function result whose type is a callable alias with a
  contract has the contract: storing or returning a named function proves
  it fits, and calls through the field or result rely on it.
- Checks that read a float `/` or `sqrt` are first asked with facts true of
  the rounded result, so bounds such as `x / y <= x` for `y >= 1.0` prove in
  milliseconds instead of timing out. `sqrt(x)` is now modeled as well as
  `x.sqrt()`.
- A method can call a function stored in one of its own fields,
  `self.step(n)`, which the compiler rejected before.
- Fixed: `aura verify` could report a false `float32` claim as proved
  when the function also named a float64 literal that is zero or infinite
  as a float32, such as `1e-300` or `1e300`. The quick first pass for
  float `+ - * /` took its bounds from those literals as written.
  `aura build --remove-proved-checks` then removed a check that fails.
- `aura verify` starts a fresh solver after a query that hits the time
  limit, and after a solver process dies: Z3 sometimes crashed on the
  query after a timeout, which ended the run with `AU5103`. A solver
  that dies twice on the same query is still reported.

## VS Code extension 0.13.0 — 2026-11-08

- Shows proof results inline: on open and save it runs `aura verify`,
  shows each check it cannot prove as a diagnostic with the
  counterexample, and ends each line whose checks are all proved with a
  `✓ proved` hint. The new `aura.verifyOnSave` setting turns it off.
- Highlights `yield`, `ghost`, and `lemma def`. Bundles language server
  0.13.0; the semantic interface version stays 20.

## 0.13.0 — 2026-11-08 (technical preview)

Aura 0.13.0 adds generators, associated types, and static verification,
and brings a multicore task runtime. A function declared `-> Generator[T]`
may `yield`, traits can declare associated types, and the new
`iter.IntoIterator[T]` trait lets `for` loops, comprehensions, `enumerate`,
and `zip` take any iterable source. `aura verify` proves, with an external
Z3 or cvc5, that a program's contracts and runtime checks cannot fail:
integers, floats, lists, strings, dictionaries, sets, quantifiers,
recursion measures, class invariants, trait contracts, lemmas, ghost
locals, tasks, function values, and `extern` contracts, with a proof cache
and inline results in VS Code; `aura build --remove-proved-checks` drops
the checks it proves. Tasks now start on their parent's worker and idle
workers steal queued ones. Loops over user iterators and generators run
within 3 times Rust's time on the operation probes. Measured against 0.12.0
on the Linux measurement host, the 30
[cross-language programs](benchmarks/cross_language/README.md) take 10.0
seconds instead of 14.2 and run 12% fewer instructions, and the median
program takes 3.4 times Rust's time, down from 3.6. Breaking: an
invariant of a `for` loop over a `range(...)` call is also checked when
the range runs out, so one that only held inside the range now fails.
`yield`, `ghost`, and `lemma` are contextual words, so existing names keep
working. The semantic interface stays 20, and the native cache format
stays `v10`.

- A type alias of a callable type may end with `:` and a block of
  `requires` and `ensures` clauses. A parameter of that type has the
  contract: `aura verify` proves the `requires` at each call through it and
  assumes the `ensures`, and proves that a named function passed as one
  fits the contract. Calls through adapted callables (`Alias(function)`)
  are followed too.
- An `extern "C"` function may end its signature with `:` and an indented
  block of `requires` and `ensures` clauses: a trusted contract. `aura
  verify` proves the `requires` at each call and assumes the `ensures`
  after it; the program checks neither.
- `aura verify` proves the `requires` of a task's target where the task
  starts, and gives the task's result the target's `ensures` when
  `result`, `poll`, or `result_or` reads it.
- `aura verify` follows function values that name one function: a call
  through `g = inc` proves `inc`'s `requires` and assumes its `ensures`. A
  function value with a `requires` that is passed on, stored, or chosen on
  different paths is still reported where the verifier stops following it.
- `aura verify` models `float32` and `float64` as IEEE-754 values, with
  rounding, NaN, infinities, and signed zeros. It proves float division by
  zero cannot happen, that `as` casts between floats and integers are exact
  or in range, and float contracts and assertions. A solver answer stopped
  at the time limit is reported as undecided instead of an error.
- `aura verify` models `str`, `dict`, and `set`. Strings are sequences of
  characters with `+`, comparisons, `len`, `in`, `contains`, `starts_with`,
  and `ends_with`; dictionaries and sets with integer or `str` keys track
  which keys they hold, their length, and a dictionary's values. A new
  `key present` check proves each `d[k]` read and `set.remove` finds what
  it looks for, and quantifiers range over a `set` or a dictionary's
  `keys()`. Lists of `str` are modeled element by element.
- The VS Code extension shows proof results inline: on open and save it
  runs `aura verify`, shows each check it cannot prove as a diagnostic
  with the counterexample, and ends each line whose checks are all proved
  with a `✓ proved` hint. The `aura.verifyOnSave` setting turns it off.
- `aura build --remove-proved-checks` also removes the integer overflow and
  zero-divisor checks, and the `assert`, `ensures`, loop `invariant`, and
  `decreases` checks, that `aura verify` proves can never fail, and tells
  LLVM that proved integer arithmetic does not wrap. It reports how many
  checks of each kind it removed. A function's `requires` stays checked.
- `ghost name = value` declares a local only the verifier reads. The program
  never computes it, and an `assert` or loop clause that reads one is
  proved by `aura verify` and not checked when the program runs. Ghost
  values are pure and may call `spec def` functions; ordinary code cannot
  read a ghost local.
- A `for` loop over a `range(...)` call checks its invariants once more when
  the range runs out, with the target at the range's end, so after
  `for i in range(n)` an invariant holds with `i == n`. An invariant that
  only held inside the range, such as `invariant i < n`, now fails at the
  end of the loop. `aura verify` models lists of tuples and classes element
  by element, and quantifiers over several `for` clauses, tuple targets,
  `enumerate`, and `zip`; `enumerate` and `zip` may now appear in
  contracts. It also proves that objects of classes with invariants keep
  them where they cross a function boundary (calls of public read-only
  methods, arguments, results, and `mut` parameters) and assumes it on the
  other side, so a public getter starts from a valid object.
- Methods may declare `decreases`, and functions that call each other in a
  cycle check at each call between them that the callee's measure is
  smaller than the caller's; `aura verify` proves both. A measured function
  calling a measured helper outside its cycle is not compared.
- A class may declare `spec def` methods, which conditions may call (and
  `old(self.headroom())` may read), and a `spec def` may state `requires`
  clauses that `aura verify` proves wherever a contract uses it.
- A trait implementation may add `ensures` clauses to the trait method's
  and state its own `requires` in place of the trait's; `aura verify`
  proves that the trait's `requires` imply the implementation's, and calls
  through the trait rely on the trait's contract.
- `aura verify file.au` proves, with an external Z3 or cvc5, that a
  program's checks cannot fail: integer overflow, zero divisors, list
  indexes, `assert`, `requires`, `ensures`, loop `invariant` and
  `decreases`, and class invariants. Each function is proved on its own
  from its callees' contracts. A check that can fail is reported as
  `AU5101` with a counterexample; `AU5102` when the solver gives up,
  `AU5103` when no solver runs, and `AU5104` for a step outside the
  modeled subset (floats, strings, and other collections for now).
  `--format json` prints one entry per check. See the new Verification
  manual page. Results are kept in a proof cache, so an unchanged function
  is answered without the solver; `--no-cache` turns it off. Quantified
  contracts (`forall`, `exists`, and `all`/`any` over one `for` clause) are
  proved and assumed, so a loop invariant can describe a whole list.
- A function may declare a `decreases` measure. It is checked on entry,
  where it must be at least 0, and before each call the function makes to
  itself, where the measure of the arguments must be smaller; `aura verify`
  proves both, so a recursion with a measure is proved to end. The
  arguments the measure reads must be pure.
- A trait method may state `requires` and `ensures`. Every implementation
  inherits them (it may repeat them exactly or leave them out), they are
  checked in each implementation, and `aura verify` proves each
  implementation keeps them and relies on them at calls through the trait.
- `lemma def` declares a proof: a function with no result whose `ensures`
  state a fact. `aura verify` proves it once and relies on it at each call;
  a call written as a statement is erased at run time. A recursive lemma
  with `decreases` is a proof by induction.
- `aura build --remove-proved-checks` leaves out the list bounds checks of
  element reads and borrows that `aura verify` proves can never fail. It is
  off by default; debug builds keep every check.
- The book gains a section on contracts and `aura verify` (11.4).
- Generator functions: a module-level function declared `-> Generator[T]`
  (from `iter`) may `yield` values. Calling it runs nothing; each `next`
  runs the body to its next `yield` on a stack of its own, on both the
  interpreter and native builds. `Generator[T]` implements `Iterator[T]`, so
  `for` loops take it, and `close()` stops it with its `with` exits run
  once. A trap in the body is a trap of the caller's task, and the call
  chain names the generator. A body may sleep, receive from a `Queue`, or do
  file I/O; the wait suspends the calling task. Misuse reports `AU2049`.
- Comprehensions, `invariant` clauses, `enumerate`, and `zip` take
  iterator sources. `for` loops over `enumerate(it)` and `zip(a, b)` of two
  iterators stay lazy, so an endless generator can be zipped with a finite
  one; a comprehension collects its iterator source first. `Iterator[T]`
  gains `collect(own self) -> list[T]`. `zip` of a collection with an
  iterator reports `AU2002`.
- Associated types: a trait can declare `type Name: Bound` lines, written
  `Self.Name` in its methods, and each implementation fixes them with
  `type Name = T`. The fixed type must satisfy the bounds (`AU2002`).
- New `iter.IntoIterator[T]` trait with `type Iter: Iterator[T]` and
  `into_iter(own self) -> Self.Iter`. `for` loops, comprehensions,
  `enumerate`, and `zip` consume an `IntoIterator` value through
  `into_iter()`.
- Fixed: a default trait method failed in the compiler's lowering ("assigns
  untyped local") when an implementation with a bounded type parameter,
  such as `impl[I: Iterator[int64]] Trait for Wrap[I]`, inherited it.
- Fixed: a `for` loop over a generic `I: Iterator[T]` parameter failed in
  the compiler's lowering with a wrong-enum match error.
- Fixed: `for x in value.method():` where `method` takes `own self` reported
  a false "use of moved value" on the receiver.
- A function or method can bound a type parameter by a trait with
  associated types, as in `def total[S: IntoIterator[int64]](source: own S)`.
  Each associated type becomes a hidden type parameter `S.Iter` that the
  signature and body can name, and a call infers it, and any type parameter
  only the bound names, from the argument's implementation. A `for` loop
  over such a parameter calls `into_iter()`. Class, enum, and
  implementation bounds still report `AU2002`.
- Fixed: a method of a bounded generic implementation, such as
  `impl[T: Greet] Greet for Wrap[T]`, could not call another method of the
  same trait on `self` ("unsupported method call").
- Faster loops over user iterators and generators. A `for` loop over a
  class with an explicit `impl Iterator[T]` (no type parameters, `T` a
  number, `bool`, `str`, or a class of the module, and `next` returning
  `Step.End` or `Step.Item(value)`) no longer builds a `Step` per item. A
  `for` loop over a call of a module generator whose parameters and locals
  are numbers, `bool`, or `str` runs the generator as a state machine
  instead of on its own stack, and when the generator has one `yield` and
  calls nothing, runs its body in place. The call may also be held in a
  variable that only the loop reads. The operation probes now measure 2.3x
  Rust for `iterator_next` (from 309x) and 1.2x for `generator_next` (from
  1,620x). Output, diagnostics, and trap call chains are unchanged. Small
  native functions that only compute on numbers also skip their call-frame
  record.
- Faster generators passed around as values and generators with
  collection or class locals. A call such as `total(upto(n))`, or
  `g = upto(n)` followed by `total(g)`, where `total` takes an
  `own Generator[T]` parameter and loops over it once, now runs the loop
  over the generator directly instead of switching stacks per item, and so
  does a generator that loops over another one it was passed
  (`total(doubled(upto(n)))`). Generators whose parameters and locals are
  lists, dicts, sets, or classes of the module, that loop over a list or
  over another generator call, or that assign a local's field or element,
  run as state machines or in place too. The new operation probes measure
  `generator_value` 1.2x Rust (from 1,617x), `generator_pipeline` 1.2x
  (from 2,021x), `generator_list` 1.4x (from 1,619x), and
  `generator_class` 5.6x (from 1,623x; the same loop without a generator
  costs the same). Output, diagnostics, and trap call chains are unchanged,
  except that a trap in a generator run in place inside another generator
  run in place names only the innermost one.
- Faster field access on class locals a function builds itself. A local
  assigned only from a constructor call and otherwise used only through its
  fields (`counter.count += 1`, `counter.name += "x"`) no longer checks the
  instance's layout on each field read or write. `generator_class` drops to
  2.0x Rust (from 5.6x).
- Fixed: `aura fmt` removed the space in `yield (a, b)`, which turned the
  statement into a call of a function named `yield`.

- Tasks start on their parent's worker, and an idle worker steals half of
  another worker's queued tasks that have not run yet. A task stays on the
  worker that first runs it. Spawning and then joining a task drops from
  about 119 to 7 microseconds on 4 workers, and 16 uneven CPU jobs finish
  in about 300 ms instead of 686.
- Finished task stacks are kept in a per-worker pool and handed to the next
  task of the same size. Cancelling 1,000 parked children takes about 10 ms
  instead of 60, wakes and task starts do less work, and a parked task
  holds about 7.3 KB instead of 7.7.
- The entry of each function on a call cycle is a scheduling point, so a
  deeply recursive task with no loop no longer starves the other tasks on
  its worker (a 1 ms sleep beside `fib(35)` on one worker wakes 1 to 7 ms
  late instead of 137 to 187).
- `text += x` on a `str` local appends in place when nothing else holds
  the string, so a loop of appends is no longer quadratic.
- Faster `json.parse`, `json` writes, small-dict lookups and inserts, and
  `json.Value` copies (`docdb` and `json_roundtrip`).
- A `match` on an enum that misses cases names the exact `case` arms to
  add (or `case _:`), and for `Result.Ok(None)` says that this is how
  `io.read_line` reports end of input. The book's first `read_line`
  listing now runs as written.

## VS Code extension 0.12.0 — 2026-11-03

- Highlights the contract clauses `requires`, `ensures`, `invariant`, and
  `decreases`, the `spec def` modifier, and the new builtins `eprint`,
  `ord`, and `chr`. Bundles language server 0.12.0; the semantic interface
  version stays 20.

## 0.12.0 — 2026-11-03 (technical preview)

Aura 0.12.0 adds contracts, iteration over your own types, a builtin
prelude, and a stricter task and error model. Functions, loops, and classes
can declare `requires`, `ensures`, `invariant`, and `decreases` clauses that
are checked at run time (verification V1), and a `for` loop iterates any
type that implements the new `iter.Iterator[T]` trait. The prelude gives
every module `Ord`, `Add`, and `From`, and `Result` gains `is_ok`,
`unwrap_or`, `map`, and friends. New builtins `ord`, `chr`, `eprint`, and
`str.chars()` arrive, `range` takes a step, and *The Aura Programming
Language* book replaces the Learn track and tutorials. Breaking: an unused
`Result` is an error (`AU2018`; discard one with `_ = expression`), a
`TaskGroup` can only be a `with` item (`AU2019`), and the first child failure
cancels its siblings. `ord`, `chr`, and `eprint` are now builtin names.
There is no performance work in this release: measured against 0.11.0 on
the Linux measurement host, the 30
[cross-language programs](benchmarks/cross_language/README.md) execute the
same instructions, and the median program stays near 3.8 times Rust's time.
The semantic interface stays 20, and the native cache format stays `v10`.

- **Breaking:** a `TaskGroup` can only be created as a `with` item
  (`with group = TaskGroup():`). `TaskGroup()` anywhere else is `AU2019`, so
  no task can outlive the block that started it. Pass the group to helpers as
  `mut TaskGroup` (ADR-0071).
- **Breaking:** the first child failure in a `TaskGroup` cancels the group,
  as `asyncio.TaskGroup` and Trio do. Siblings see cancellation at their next
  wait or `cancelled()` check instead of running to completion (ADR-0071).
- **Breaking:** an expression statement whose value is a `Result` is now an
  error (`AU2018`), so a failure can't be dropped by accident. Handle the
  `Result` with `try` or `match`, or discard it on purpose with
  `_ = expression`. `_ = ...` binds no name and may repeat. Calls such as
  `queue.put(value)` that used to stand alone need `_ =` (ADR-0070).
- `range` takes an optional third `step` argument: `range(0, 10, 2)` counts
  by twos and `range(10, 0, -1)` counts down. A zero step stops the program
  with `AU4001`.
- `enumerate(xs, start=1)` (or `enumerate(xs, 1)`) counts from `start`
  instead of zero.
- New `eprint(value)` builtin: renders like `print` and writes the line to
  standard error. `eprint` is now a reserved builtin name (`AU2007` for a
  top-level `def eprint`).
- Strings accept the `\r` (carriage return) escape.
- A written function type with an unnamed slot, such as `def(int64) -> bool`,
  accepts a function whatever its parameter is called, so
  `check: def(int64) -> bool = is_slow` no longer needs an adapter. Named
  slots still require the same name.
- A lambda passed to a generic parameter such as `f: def(T) -> U` now infers
  `U` from its body.
- `counts[key] += 1` and the other compound assignments on a `dict[str, V]`
  or `dict[bytes, V]` index borrow the key instead of moving it.
- A builtin prelude (ADR-0069) declares `Ord`, `Add`, and `From` for every
  module and implements `Ord` and `Add` for the numeric types and `str`, and
  `From` for the lossless numeric widenings, so `largest[T: Ord[T]]` works on
  `int64` and `str` with no declarations. A module that declares its own
  trait with one of these names keeps it.
- `Result` has `is_ok()`, `is_err()`, `unwrap_or(default)`, `map(f)`, and
  `map_err(f)`.
- Fixed: a generic function that returns a type parameter from every arm of
  a `match` failed to build natively with "unsupported value coercion from
  `None`".
- Documentation: *The Aura Programming Language*, a new book at `/book/`,
  replaces the Learn track and the `tutorials/` directory. Old `/learn/`
  links no longer resolve; start at `/book/`.
- New `ord(text)` and `chr(code)` builtins convert between a one-character
  `str` and its Unicode scalar value, and `str.chars()` returns a string's
  scalars as one-character strings. A wrong length or an invalid scalar value
  stops the program with `AU4003`.
- `min` and `max` accept `str`: two or more strings, or a list, set, or span
  of them. The result is a copy.
- Functions and methods can declare contracts. `requires` clauses state
  what a caller must provide and `ensures` clauses state what the function
  promises, with `result` naming the return value. Both are checked at run
  time on every call, and a failed clause stops the program with `AU4009`,
  naming the clause. Conditions must be pure `bool` expressions; an impure or
  misplaced clause is rejected with `AU2048`. `requires` and `ensures` stay
  ordinary names everywhere else.
- Loops can declare contracts too. `invariant` clauses at the top of a
  `while` or `for` body are checked on every pass, and a `while` loop's
  `decreases` clause names an `int64` measure that must stay at or above 0
  and get smaller every iteration. Failures report `AU4009`.
- Classes can declare `invariant` clauses in their body. They are checked
  after every construction and on entry to and return from each `public`
  method that takes `mut self`. The method name `__invariant__` is now
  reserved.
- Contract conditions can use `old(expr)` in `ensures` for a parameter's
  value on entry, `forall(x in xs, condition)` and `exists(...)`, and
  `spec def` helper functions, which only contracts and other `spec def`
  bodies may call. The new [Contracts](docs/manual/contracts.md) manual page
  covers all of it.
- New builtin `iter` module with the iteration protocol: `enum Step[T]`
  (`Step.Item(value)` and `Step.End`) and `trait Iterator[T]` with
  `next(mut self) -> Step[T]`. A `for` loop iterates any class or enum that
  implements `Iterator[T]`: the bare form consumes the iterator, and
  `for x in mut it:` borrows it so a later loop can continue where a
  `break` left off.
- A unit variant of an imported generic enum, such as `opt.Opt.Nothing`,
  now takes its type arguments from the expected type, as an unqualified
  variant already did. It used to report a return type mismatch.
- **Incompatible:** `ord` and `chr` are now reserved builtin names, so a
  module-level function with either name is rejected with `AU2007`.

## VS Code extension 0.11.0 — 2026-10-31

- Debugs Aura programs. A new `aura` debug type, a **Debug File** command,
  and a Debug lens above `def main` build the file with
  `aura build --debug` and debug it with LLVM's `lldb-dap`: breakpoints,
  stepping, the call stack, and locals. The `aura.lldbDapPath`
  setting names the adapter when it is not found on its own. Bundles
  language server 0.11.0; the semantic interface version stays 20.

## 0.11.0 — 2026-10-31 (technical preview)

Aura 0.11.0 adds the `sorted`, `reversed`, and `list` builtins, list `+`
and `*`, and slice steps, and Aura programs can now be debugged with
`aura build --debug` and the VS Code extension. It also speeds up the
programs that were furthest behind Python: file calls hand off to the
blocking-I/O pool for less, read-only dictionary lookups and `json.parse`
do less work, borrowed list elements are lent instead of copied, and
one-character string patterns scan with `memchr`. Measured in the same
passes on the Linux measurement host, the 30
[cross-language programs](benchmarks/cross_language/README.md) take 16.4
seconds instead of 0.10.0's 17.9, the median program is 3.7 times Rust's
time instead of 3.9 times and 0.40 times Python's, and no program is
above 8 times Rust. `file_io` went from 2.4 to 1.5 times Rust, `docdb`
26% faster, and `regex_match` from 7.4 to 6.5 times Rust. Breaking:
`sorted`, `reversed`, and `list` are now builtin names. A task group no
longer cancels a child waiting on file I/O when its block ends. The semantic
interface stays 20, and the native cache format stays `v10`.

- New builtins `sorted`, `reversed`, and `list`, list `+` and `*`, and
  slice steps (ADR-0066). `sorted(values, key=..., reverse=...)` returns a
  new stably sorted list of a list, span, set, or `Range`, ordered as
  `list.sort` orders. `reversed(values)` and `list(values)` return new
  lists. `xs + ys` concatenates two lists, `xs * n` and `n * xs` repeat
  one, and `items += more` extends `items` in place.
  `values[start:end:step]` works on lists, spans, and `str`, so
  `text[::-1]` reverses a string. A zero step, or a negative-step slice
  whose start is outside the value, stops the program with `AU4003`;
  endpoints are not clamped. Breaking: `sorted`, `reversed`, and `list`
  are now builtin function names, so a top-level `def` with one of those
  names is rejected with `AU2007`.
- Aura programs can be debugged. `aura build --debug -o app app.au` builds
  an unoptimized binary with DWARF line tables, function names, and local
  variables, kept unstripped (with `app.dSYM` on macOS). The VS Code
  extension adds an `aura` debug type, a **Debug File** command, and a
  Debug lens above `def main`. Each builds the file and debugs it with
  LLVM's `lldb-dap`: breakpoints, stepping, the call stack, and locals,
  with `str`, `list`, `dict`, and other values shown as `print` writes
  them and class fields shown one by one. Unions, callables, and classes
  with a field of more than one word are not shown yet. See ADR-0067.
- A new empty list such as `mut following: list[int64] = []` starts out
  with its type already recorded, and appending a scalar of the kind the
  list stores keeps that record. Before, the next assignment or call
  checked the type again in the runtime. `regex_match`, which builds two
  such lists for every byte it scans, runs 19% fewer instructions
  (0.59 s -> 0.53 s).
- `str.replace` and `str.count` with a one-character pattern scan for
  that byte directly instead of building a substring searcher on each
  call. `template_render`, whose HTML escape is five such `replace`
  calls, runs in about 0.91 s instead of 1.06 s. `str.split` with a
  one-character separator, such as a CSV comma, does the same, and
  f-string parts no longer check their text for ASCII twice:
  `csv_aggregate` runs 6.6% fewer instructions.
- In `for item in items: f(item)`, where `f` only borrows its parameter,
  native code now lends `f` the list's own element instead of copying it
  into a new box for each step. A loop that passes each element of a
  `list[json.Value]` to such a function runs about 30% fewer
  instructions; `json_roundtrip` runs in about 0.56 s instead of 0.58 s.
- `json.parse` reads valid JSON in one pass that builds the tree as it
  goes, checking the depth and size limits on the way, and copies an
  object key or a string without escapes straight from the source. Text
  it does not take as plainly valid goes to the previous parser, which
  reports the same errors as before. Parsing is about 20% faster, and
  `json_roundtrip` runs in about 0.59 s instead of 0.67 s.
- `json.as_int`, `json.as_float`, and `json.as_bool` no longer make a
  result box in native builds when the result is matched or kept as a
  local: one runtime call reads the payload straight into the union's
  words. This cuts about 8% of `docdb`'s instructions.
- A read-only `match d.lookup(key)` whose `Found` arm only reads the
  value or passes it to calls now finds the entry once in native builds:
  the test for the key and the copy of its value come from one probe,
  instead of a key test, a second probe and a separate walk to copy the
  value. This covers dictionaries held in local variables and in class
  fields. `docdb` runs in about 1.49 s instead of 1.88 s, and
  `json_roundtrip` in about 0.69 s instead of 0.88 s.
- File calls hand off to the blocking-I/O pool for less: a pool worker
  that just finished a job checks for the next one for 50 microseconds
  before it sleeps, a new job wakes one sleeping worker instead of all of
  them, and the calling task checks for its result for 50 microseconds,
  running its worker's other ready tasks meanwhile, before it parks. A
  one-shot call such as `fs.write_string` or `fs.read_to_string` takes
  about 8 microseconds instead of 38 on a RAM disk, about what Python
  takes, and `file_io` runs in about 0.45 s instead of 0.76 s.
- Closing an `fs.File` opened for writing, writing out other files'
  buffers before a file-system call, and `fs.exists` now run on the
  blocking-I/O pool instead of the worker thread in native builds, so a
  slow disk no longer holds up the worker's other tasks.
- Fixed: leaving a `with TaskGroup()` block could cancel a child task that
  was waiting on a file, process, or JSON call running on a helper thread,
  because the check for stuck children took that wait for one no task could
  end. The block then went on before the child finished, so a file the child
  wrote could be missing or empty. Such a wait now counts as able to finish.
  This was in 0.10.0 too, more often.

## VS Code extension 0.10.0 — 2026-10-30

- Bundles language server 0.10.0. The semantic interface version stays 20.
  The extension and the language server have no other changes.

## 0.10.0 — 2026-10-30 (technical preview)

Aura 0.10.0 ships phase 5 of the plan to bring Aura to Rust speed on the
30 [cross-language programs](benchmarks/cross_language/README.md): fewer
values in boxes and cheaper boxes for the rest. Payload-free variants are
shared, a repeated type tag costs one compare, text is made from a byte
slice without the slice, instance fields and element views are read in
place, small blocks come from per-thread lists, and values a function
only reads are passed where they lie. Measured in the same passes on the
Linux measurement host, the 30 Aura programs take 20.9 seconds instead of
0.9.0's 26.1, the median program is 3.9 times Rust's time instead of 4.6
times and 0.40 times Python's instead of 0.50 times, and Aura is faster
than Python on 25 programs instead of 22. `sql_engine` went from 21.8 to
5.9 times Rust; `regex_match`, at 8.6 times, is the one program above 8
times. Two 0.9.0 traps on
read-only uses of a module constant's fields are fixed. The semantic
interface stays 20, and the native cache format stays `v10`.

### Performance

- A boxed value remembers the runtime type tag it was last given through a
  generated tag cell, and generated code skips the tag call when the box
  already carries the same tag. A write that may change the value's shape
  clears it. Methods reached only by direct calls keep `self` untagged, as
  functions already did. `regex_match` runs 9.9% fewer instructions and
  `interpreter` 13.7% fewer. A boxed value grows from 192 to 208 bytes.
- `str.from_bytes(bytes[a:b])` reads the bytes where the list keeps them
  instead of copying the slice into a new list, and a `match` on its
  result whose `Err` arm binds nothing keeps only the text in native code,
  with no `Result` built, tagged, or matched by name. The SQL tokenizer in
  `sql_engine` runs 55% fewer instructions and the whole program 26.7%
  fewer; `mini_browser` runs 8.4% fewer.
- A `match` on `parse_int32`, `parse_int64`, or `parse_float64` whose
  `Err` arm binds nothing keeps only the parsed number in native code: no
  `Result` and no error text is built, tagged, or matched by name.
  `csv_aggregate` runs 6.6% fewer instructions.
- A variant with no payloads, such as `Tree.Leaf` or `Light.Red`, is one
  shared, frozen box in native code: building it allocates nothing,
  copying or dropping it counts nothing, and payloads, fields, and lists
  hold it as it is. A new variant's box starts with its type's tag, so
  passing it to a function tags nothing. The payload and field blocks of
  values in their typed layouts come from a per-thread cache of small
  blocks, and each thread keeps up to 1,024 freed boxes instead of 256.
  `binary_trees` runs 48% fewer instructions and in about 3.8x Rust's
  time, down from 8.7x.
- A comparison, `in` test, or length test that reads a `str`, list, set,
  or dict field of an instance reads the field where it lies in native
  code instead of copying it first. `mini_browser`, whose style rules
  compare tag and class fields for every node, runs 16.9% fewer
  instructions.
- Fixed: in native code, a length, membership, or other read-only call on
  a list, set, or dict field of a module constant, such as
  `DEFAULTS.names.len()`, stopped the program with "a module constant
  cannot change". The read now uses a copy of the field instead of taking
  it out of the constant.
- Native code follows more element paths itself instead of walking them
  in the runtime: fields of a read-only `view` of a class element, such
  as `node.tag` for `view node = nodes[i]`, are read, lent, and looped over
  in the element's box; a `str` element of a list field, such as
  `template.texts[i]`, is checked and copied out of the field's box; and
  an append, insert, extend, set add, or dict index write on an element,
  such as `adjacency[u].append(arc)`, changes the element where its list
  keeps it instead of copying it and storing the copy back.
  `graph_paths` runs 47% fewer instructions, `template_render` 25%,
  `mini_browser` 20%, and `sql_engine` and `lru_cache` 5%.
- Reading a list field through a `view` of an element of a module
  constant, such as `"x" in node.classes` for `view node = NODES[0]`,
  stopped the program with "a module constant cannot change". It reads a
  copy of the field now, as a field of the constant itself already did.
- Programs, and the `aura` tools, allocate through a new allocator in
  the runtime. Each thread keeps its freed blocks of up to 1 KiB on a
  list for each 16-byte size and cuts new ones from a 64 KiB chunk, so a
  small block costs a few instructions instead of a search of the system
  allocator's bins. A thread with too many freed blocks of a size, or one
  that ends, hands them to a shared list that other threads take from, so
  memory stays bounded by the most a program had in use at once. Larger
  blocks still go to the system allocator. Time in the allocator falls
  from up to 35% of a program's instructions to under 3% in 29 of the 30
  benchmark programs. `order_book` runs 30% fewer instructions,
  `graph_paths` 17%, `spreadsheet` 18%, `json_roundtrip` 15%, and
  `sql_engine` 9%; `sql_engine` and `graph_paths` run in 24% and 27% less
  time. The per-thread box cache and layout block pool from the previous
  entries are gone: the allocator does their work for every block.
- Native code copies less when a function only reads what it is passed.
  A box field of an instance, such as `condition.value` in
  `compare(row[i], condition.op, condition.value)`, goes to a call whose
  parameters all borrow or take scalars where the field lies, instead of
  as a copy. A `match` on an element of a `view`, such as `match row[k]`
  for `view row = rows[slot]`, tests the variant and reads the payload in
  the element's box instead of walking the path in the runtime twice. A
  read of a list element, such as `totals[p][i]` in
  `max(totals[p][i], x)`, no longer copies `totals[p]` when the function
  also writes `totals[p][i]`, so the write that follows stays in
  generated code. `sql_engine` runs 25% fewer instructions at the check
  size and in about 60% less time at the bench size, `graph_paths` 20%
  fewer, `task_pool` 11%, and `spreadsheet` 8%.
- Fixed: `view row = rows[i]` followed by `match row[k]` failed to
  compile with AU4001 "ends parent loan before its child" when no arm or
  later statement named `row` again. The view now lasts until the match
  ends.

## VS Code extension 0.9.0 — 2026-10-29

- Bundles language server 0.9.0. The semantic interface version stays 20.
  The extension and the language server have no other changes.

## 0.9.0 — 2026-10-29 (technical preview)

Aura 0.9.0 ships phases 2, 3, and 4 of the plan to bring Aura to Rust
speed on the 30 [cross-language programs](benchmarks/cross_language/README.md).
Classes, records, tuples, enums, and unions stay in typed native layouts
and are lent instead of copied when a program reads them; strings,
dictionaries, and JSON work on their data in place; and calls, socket
reads, HTTP, and queue hand-offs cost less. On the Linux measurement host,
the 30 Aura programs take 23.5 seconds instead of 147, the median program
is 4.6 times Rust's time instead of 16 times and 0.53 times Python's
instead of 2.7 times, and Aura is faster than Python on 22 programs instead
of nine. `task_pool`, which 0.8.0 made slower, runs in 0.5 seconds instead
of 2.8. A `float32` in a list, a class field, or an enum payload now prints
its `float32` digits. The semantic interface stays 20, and the native cache
format stays `v10`.

### Changed

- A `list[float32]` prints its elements with `float32` digits, as `print`
  prints a `float32` value: `[0.1]` rather than `[0.10000000149011612]`.
  `aura run` now rounds a float literal written where a `float32` is
  expected, such as `singles.append(0.1)`, as native builds do, so both
  store and print the same list.
- A `float32` held in a class field or an enum payload declared `float32`
  prints its shortest `float32` spelling on both backends, as a `float32`
  printed directly does: `P(v=0.1)` rather than
  `P(v=0.10000000149011612)`. A field or payload whose declared type is a
  type parameter still prints the digits of its `float64` widening.
- The `AURA_RUNTIME_STATS=1` line of a native program reports
  `freed_boxes`, the boxes the program freed, and is printed after the
  module constants are freed. A program that frees everything it allocated
  reports as many `freed_boxes` as `opaque_boxes`.
- The `AURA_RUNTIME_STATS=1` line reports `conversions`, the values a
  native program built from a class, record, tuple, enum, or union kept
  in its typed layout, or wrote into one.

### Performance

- Native builds keep a list of plain records, classes whose fields are
  all `int32`, `int64`, `uint64`, `float32`, `float64`, `bool`, or other
  such classes, as the records' fields side by side in the list's storage.
  Indexing, appending, and assigning an element read and write the fields
  there, instead of copying each element into a box of its own. Moving
  such a record into or out of a box, or reading one from a field of a
  class instance, now takes one runtime call instead of one per field.
  Programs print and compare these lists exactly as before. `pop()` on a
  list of scalars also runs in native code, without a runtime call or a
  box, so `bytecode_vm` runs 86% fewer instructions at the check size.
- A `list[float32]` stores each element in 4 bytes instead of 8, and
  native code reads, writes, and appends them in place.
- Native code reads an element of a list of class instances, enums,
  lists, dicts, or other boxed values without copying it when the program
  only reads the element, as each element of a `for` loop that reads its
  fields is. The list keeps each such element in a box of its own, and the
  read borrows that box. At check size, interpreter runs 35% fewer
  instructions, mini_browser 17%, sort_records 11%, and sql_engine 7%.
- A class instance that native code builds keeps its fields in the
  class's native layout, one block with scalars and nested classes in
  place and each `str`, collection, enum, or union in a box of its own.
  Reading or writing a scalar field, such as `self.count += 1`, loads or
  stores it in the block instead of copying it through a field map, and an
  operation on a field, such as `self.items.append(x)`, works on the
  field's box where it lies. Generic classes and classes that hold
  themselves keep the map. At check size, order_book runs 83% fewer
  instructions, regex_match 81%, bank_ledger 54%, raytracer 51%,
  spreadsheet 39%, lru_cache 35%, sort_records 30%, mini_browser 29%, and
  sql_engine 26%.
- Native code changes a field of a list element where it lies.
  `counters[i].count += 1` checks the list and the element's class once
  and writes the field in the element's block, and an operation on an
  element or its field, such as `items[i].tags.append(t)` or
  `self.levels[p].append(v)`, works on that box where it lies. A class
  instance appended to a list keeps its box there. Each such write costs
  about 28 instructions instead of about 6,800. At check size,
  pubsub_broker runs 15% fewer instructions, order_book 14%,
  binary_trees 10%, and spreadsheet 6%.
- Native code reads an element of a list held in a class field, such as
  `self.asks[level][head]`, without copying it when the method only reads
  the element. A new typed list, `[]` or `list[int64]()`, takes one
  runtime call and starts in the storage form of its element type, so its
  first `append` runs in native code. A list, dict, or set appended to a
  list keeps its box there, and a value that already has the type a tag
  names is not tagged again. At check size, order_book runs 27% fewer
  instructions, regex_match 17%, file_io 16%, lzw_compress 10%,
  kv_server 9%, and astar_pathfinding 9%.
- The compiler hands the runtime each class layout as the offsets it
  computed, so a native program with classes neither links the layout
  builder nor runs it at startup.
- Native code keeps each variant of an enum the program defines in the
  enum's native layout: one block with scalar payloads in place and each
  other payload, a recursive one included, in a box of its own. A `match`
  tests the variant by comparing its index instead of its name, reads a
  scalar payload where it lies, and binds any other payload by sharing its
  box, so matching a tree no longer copies the subtree under each node.
  Native code also skips retagging a value that already carries its
  static type. At check size, binary_trees runs 69% fewer instructions,
  interpreter 56%, spreadsheet 10%, and lzw_compress 8%.
- A union value shares its type instead of owning a copy, so building,
  matching, and dropping one no longer copies and frees the whole type.
  The `str | None`, `int64 | None`, and `(str, str) | None` results of
  text, I/O, and `json` helpers come ready-made rather than built anew on
  each call. Native code reads such a result into a `match own` by moving
  its payload out, where it used to copy the string twice. A `Result`
  that native code builds keeps its payloads in its enum layout, and
  `try` reads them in place. At check size, kv_server runs 39% fewer
  instructions, pubsub_broker 36%, bank_ledger 26%, http_api 19%, docdb
  17%, and mini_browser 16%.
- A function that only direct calls reach no longer takes a reference to
  each shared argument and its shared `self`: the caller passes the value
  it holds, and the callee neither retains nor releases it. The language
  already keeps a shared parameter from being rebound or changed during
  the call, so nothing observable changes. Function values, tasks,
  closures, cleanups, `From` conversions, methods picked at run time, and
  functions returning a view keep the old convention. Across the 30
  benchmark programs, generated code retains values 34% less often; at
  check size, sql_engine runs 17% fewer instructions, lru_cache 17%,
  spreadsheet 11%, json_roundtrip 10%, and template_render 5%.
- A local or a `mut` parameter passed to a `mut` parameter or a `mut
  self` receiver of a direct call now moves into the call and comes back
  through the call's write-back, instead of the call taking a new
  reference that the write-back then drops. Calls through a function
  value and methods picked at run time keep the old convention, and so
  does a value a `with` block cleans up. Across the 30 benchmark
  programs, generated code now retains values 62% less often than before
  these two changes (1,062,951 to 400,936); regex_match, nbody, and
  raytracer retain almost nothing, and regex_match runs 1.9% fewer
  instructions.
- A collection write through a local or a `mut` parameter, such as
  `swap`, `append`, `remove`, `extend`, `sort`, a `dict` or `set` write,
  or an `Array` `set`, no longer stores the collection back into the
  local after the runtime changed it in place, which took a reference to
  the collection and dropped the old one. astar_pathfinding runs 10%
  fewer instructions and graph_paths 4%; both, with order_book,
  markdown_render and regex_match, now retain nothing.
- A match arm's payload binding, such as `left` in `case Expr.Binary(op,
  left, right)`, now holds the box the variant keeps the payload in
  instead of a new reference to it, when the arm only reads the binding
  or passes it to a shared parameter. The binding takes its own reference
  only if the scrutinee may change or go away while the binding is still
  to be read. A payload a pattern ignores with `_` is no longer read.
  interpreter runs 11% fewer instructions, binary_trees 9.5%, and
  bank_ledger 2.6%. With the three changes above, generated code now
  retains values 92% less often across the 30 benchmark programs
  (1,062,951 to 87,876).
- `abs`, `min`, `max`, `sqrt`, and `round` on number locals and literals
  now compute in machine words in native builds instead of boxing each
  argument and the result. `abs` of the smallest signed value still
  stops the program with the same message. The helpers that check or
  replace a value inside a collection for an element loan no longer
  allocate a result. Native builds of the 30 benchmark programs allocate
  19% fewer boxes; image_filters runs 93% fewer instructions, nbody 49%,
  raytracer 34%, astar_pathfinding 33%, and spreadsheet 17%.
- A dictionary lookup such as `match table.lookup(key)` no longer takes a
  reference to its key when the key is a parameter, or a local that does
  not change while the lookup's element is in use; the lookup reads the
  key where it lies. An `int`, `float`, or `bool` value found by `get` is
  read straight out of the dictionary. A plain named function passed to a
  list's `sort(key=...)`, `map`, or `filter` is called directly, so it
  borrows each element instead of taking a reference to it. A `str` bound
  from a narrowed union, such as `digits` in `case str as digits`, holds
  the union's string while the arm only reads it. With the changes above,
  generated code now retains values 98% less often across the 30
  benchmark programs (1,062,951 to 16,507); json_roundtrip,
  csv_aggregate, lru_cache, bank_ledger, and sort_records now retain
  nothing.
- A `copy class` value that native code boxes, for example to put it in
  a queue, return it from a task, or keep it in an enum payload, now
  keeps its bytes in its class's layout instead of being converted field
  by field, and code that takes it back out reads the bytes where they
  lie. A list literal of numbers, `bool` values, or `copy class` values
  builds its list from the elements' bits instead of boxing each one, and
  the first record pushed into an empty list no longer goes through a
  runtime value. graph_paths runs 6.3% fewer instructions, raytracer
  7.3%, and mini_browser 2.3%.
- A value a native program moves into a task, such as a freshly built
  record or list passed to `group.start`, or a local passed for the last
  time, now moves to the task without a lock when nothing else holds it.
  Before, every task argument was shared, so each read of it on either
  side took a lock and missed the inline list reads. A probe that starts
  2,000 tasks reading records and lists moved into them runs 80% fewer
  instructions.
- A native program builds each module constant that is not a plain
  number once and freezes it, so every task reads it in place without a
  lock or a reference count, and a read finds it with one load instead
  of a lookup by name. A probe that reads list and `dict` constants in
  loops and in tasks runs 70% fewer instructions.
- Native builds keep an enum or union field of a class in a box of its
  own, so reading or writing it moves that box instead of converting the
  field's bytes, move a payload out of an enum variant with `match own`
  as the box it is, and read a record popped off a list of records where
  it lay. Appends that reach the runtime store a scalar's bits directly,
  and a value passed to a `mut` parameter, or moved into a call, is no
  longer given its type again. `nbody` runs 33% fewer instructions,
  `astar_pathfinding` 18%, `graph_paths` 15%, `interpreter` 12%, and
  `regex_match` 11%, and 29 of the 30 cross-language programs convert no
  value between a typed layout and a runtime value.
- With the second phase of the Rust-speed plan done, the 30
  cross-language programs run in 48.5 s instead of 147 s on a Linux
  container, a median of 8.2x Rust instead of 16x, and 19 of them run
  faster than Python 3.13 instead of 9.
- Strings and element views copy less. A `str` value records whether its
  bytes are all ASCII, so its length and slices need no decoding, and a
  string of at most 29 bytes keeps its bytes in place without allocating.
  A read-only element view passed to a function, such as
  `view row = self.rows[slot]` passed to `matches(row, conditions)`, and
  a selection inside it such as `row[i]`, read the element where the list
  keeps it instead of copying it. `sql_engine` runs 40% fewer
  instructions, `word_freq` and `template_render` 19%, `csv_aggregate`
  17%, and `mini_browser` 16%.
- A call that passes a `mut` argument no longer goes through the runtime
  to hand over write-through sinks when there are none to hand over, so
  such calls keep the frame push generated code does in place. A
  `match mut counts.lookup(key)` that updates an `int64` entry finds the
  entry once and updates it where the dict keeps it. `raytracer` and
  `hashing` run about 69% fewer instructions, `interpreter` 49%,
  `graph_paths` 38%, `lru_cache` 36%, and `csv_aggregate` 23%.
- String operations read their texts in place. `a + b` on two strings,
  `starts_with`, `ends_with`, `contains`, and `replace` no longer copy
  their operands; a literal argument to the three tests needs no box; a
  copy of a `list[str]` element such as `words[i].clone()` reads the list
  directly and copies once; and `split_whitespace`, `lines`, `to_lower`,
  `to_upper`, and string literals keep short results inside the value.
  `word_freq` runs 26% fewer instructions, `sort_records` 15%,
  `template_render` and `http_api` 13%, `text_diff` 12%, and
  `csv_aggregate` 11%.
- f-strings, `replace`, and `list[str]` literals make fewer boxes. A `str`
  part of an f-string is appended from where it lies, an `int64` part
  with a format spec such as `{cents % 100:02}` is formatted from its
  word, `replace` with two literal arguments reads them in place, and a
  list literal of `str` literals builds its elements without a box each.
  `template_render` runs 30% fewer instructions, `text_diff` 24%,
  `spreadsheet` 13%, and `sort_records` 11%.
- `match mut d.lookup(key)` finds the entry once. The presence test and
  the update of a found `int64` value share one probe, and
  `d[key] = n` stores an `int64` value without boxing it. `lru_cache`
  runs 8% fewer instructions, `interpreter` 7%, `lzw_compress` 7%,
  `bank_ledger` 7%, and `word_freq` 4%.
- `json.parse` builds the `json.Value` directly from the text, and
  `json.dumps` writes the text straight from the value, with no second
  tree in between. A text that parses is no longer scanned again for
  syntax and number ranges. Copying a `json.Value` shares the storage of
  its lists and dicts, as copying any other list or dict does, instead of
  rebuilding the whole tree. `json_roundtrip` runs 26% fewer
  instructions, `pubsub_broker` 13%, `docdb` 10%, and `http_api` 6%.
- A call keeps its frame record for less. The push and the pop of the
  record each check one word of the frame stack, and the record's stores
  no longer force the stack's header to be read again. In a program large
  enough to compile in parallel units, a small function called only from
  its own unit is inlined again, as it is in a small program: a call that
  cost 37 instructions now costs 12. `raytracer` runs 5% fewer
  instructions and `hashing` 2%.
- `read_line` on a TCP or Unix stream reads up to 4 KB at a time instead
  of one byte per system call, and keeps the bytes past the line for the
  stream's next read of any kind. After a read that took everything the
  socket had, it waits for the socket to become readable instead of
  reading again first. A socket stays registered with the runtime's
  poller between waits. `kv_server` runs in 1.2x Rust's time, down from
  1.6x, and `pubsub_broker` in about 1.45x, down from 2.4x.
- HTTP requests and responses are parsed and rendered on the calling task
  instead of being handed to the protocol-step service and back, and
  `net.connect` or an HTTP request to a literal address such as
  `127.0.0.1:8080` connects on the reactor instead of the blocking-I/O
  pool. A loopback HTTP request no longer wakes another thread.
  `http_api` runs in 1.1x Rust's time, down from 3.2x.
- A queue receive that is matched only on `QueueReceive.Item`, as a `for`
  loop over a queue is, takes the item without building a
  `QueueReceive`, and a `put` whose result is discarded builds no
  `Result`. A task registers with a queue once instead of on every
  operation, and a queue's only receiver yields every 32 receives instead
  of after each one; receivers that take turns still alternate. A
  scheduler worker's poller gets a wake system call only while it is
  blocked, and an idle worker with no descriptor wait spins for up to 50
  microseconds before it blocks. `task_pool` runs in 2.5x Rust's time,
  down from 9.9x.

### Fixed

- An assignment to a field of a list element whose right side reads the
  same list, such as `cells[0].value = cells[0].value + cells[1].value`
  or `cells[1].seen = not cells[1].seen`, failed `aura run` and
  `aura build` with AU4001 "invalid MIR loan flow". The right side is now
  evaluated before the element is lent for the write.
- A native build trapped with AU4001 "direct backend expected `int64`,
  found `int64 | T`" when a generic function returning `T | int64` was
  called with `T = int64`, where `aura run` printed the value. The call
  now gives its result the type the union collapses to, on both backends.
- `aura check`, `aura run`, and `aura build` overflowed the stack on a
  match over a recursive enum where an arm nests a variant pattern in a
  payload and a later arm does not, such as `case Expr.Binary(Op.Add,
  right)` followed by `case Expr.Binary(_, right)`. The unreachable-arm
  check split a wildcard of the enum into its variants without end; it
  now stops at a column no earlier arm tells apart.
- A name bound in one block and bound again with another type in a
  sibling block, such as `item = 1` in one `if` and `item = "two"` in the
  next, or `input = Queue[Point](...)` and `input = Queue[Order](...)` in
  two `with` bodies, shared one local of the first type. `aura run` and
  `aura build` failed with "assigns untyped local", native builds failed
  with AU2999 on class fields, or a native program trapped with AU4001
  "a `Order` value does not fit the layout of `Point`". The same happened
  in `elif`/`else` branches, `match` arms, `for` and `while` bodies, tuple
  unpacking, `with ... as` names, and code after the block. Each such
  binding now gets a local of its own type.

## VS Code extension 0.8.0 — 2026-10-27

- Bundles language server 0.8.0. The semantic interface version stays 20.
  The extension and the language server have no other changes.

## 0.8.0 — 2026-10-27 (technical preview)

Aura 0.8.0 is the first release of the plan to bring Aura to Rust speed on
the 30 [cross-language programs](benchmarks/cross_language/README.md). It
removes the costs that made some of them quadratic or boxed every value:
`range` loops count on plain integers, lists of every scalar type are
stored and updated in place, `list.sort` is a merge sort, slices copy only
their result, `dict.remove` takes constant time, and `fs.File` buffers its
writes. On the Linux measurement host, the 30 Aura programs take 147
seconds instead of 227, the median program is 16 times Rust's time instead
of 35 times and 2.7 times Python's instead of 3.9 times, and Aura is faster
than Python on nine programs instead of four. `str` values gain an
ordering, and native builds compile a copy of each generic function for its
concrete type arguments. One program, `task_pool`, got slower, from 1.5 to
2.8 seconds: its workers now finish each tiny job so quickly that most of
its time goes to handing messages between tasks. The semantic interface
stays 20, and the native cache format stays `v10`.

### Breaking changes

- `fs.File` handles from `fs.create` and `fs.append` buffer up to 64 KiB
  of writes, as Python's files and Rust's `BufWriter` do. Writing a file
  one line at a time used to cost one blocking-pool round trip, about 65
  microseconds, per call. The program still sees every write it made:
  each filesystem operation, read through a handle, and process start
  flushes all buffered writes first, and two handles to one file write
  through. Buffers are also flushed by `flush()`, `sync()`, `close()`, the
  end of a `with` block, dropping the last reference, and program exit,
  including after a trap. Another program reading the file sees the bytes
  only after a flush, and a failed write is reported by the call that
  flushes it.
- A user `impl Ord[str] for str` no longer changes what `<` means on `str`,
  in the same way as the other built-in operators.

### Added

- `str` values compare with `<`, `<=`, `>`, and `>=` by their UTF-8 bytes,
  which is the order of their Unicode scalar values. `list[str].sort()`,
  `sort(reverse = true)`, and `str` sort keys use the same order.

### Changed

- Sorting `float64` values puts NaN after every other value, and NaNs keep
  their input order. `-0.0` and `0.0` sort as equal, so they also keep
  their input order.
- Sorting a type through its own `Ord` implementation sorts the element
  positions first and moves the elements once, so a trapping `lt` leaves
  the list unchanged. It also works in generic code bounded by `T: Ord[T]`,
  which used to fail to compile.
- The compiler and the native runtime share one rule for laying out each
  type in native memory: scalars at their width, classes and tuples as
  structs, enums and unions as a tag followed by the payload, runtime
  objects as a pointer, and a pointer to a heap block on a recursive edge.
  Generated code does not use the layouts yet, so programs build and run
  exactly as before. The design is in
  `architecture_docs/24-typed-layouts-design-note.md`.
- Native builds compile a generic function once for each set of concrete
  type arguments its calls use, such as `identity[int64]` and
  `identity[str]`, so the copy works on values of those types instead of
  boxed values of any type. A call whose types are not all known keeps
  calling the generic function. `aura mir` shows the copies. Error call
  chains name the function a copy was made from, on both backends: `pick`
  rather than `pick[int64]`. This also applies to the functions that
  `T.method()` calls already specialized, which used to show their type
  arguments. A `mut self` trait method that a generic function calls on a
  union argument, such as `poke(pet)` with `pet: Dog | Cat`, now runs in
  native builds too, where it used to stop with `AU4001`.

### Performance

- A `for` loop over a `range(...)` call counts on plain integers instead of
  stepping a `Range` value. Each step used to allocate and free a boxed
  value and call the runtime three times, about 690 instructions in a native
  build; it now costs one or two. Loops over a `Range` held in a variable
  are unchanged.
- Native code stores `xs[i] = v` and `xs[i] op= v` on a `list[int64]`,
  `list[float64]`, or `list[bool]` straight into the list's unboxed
  storage, without a runtime call or a box. A `float64` element update in
  a loop costs 26 instructions instead of 1,318. Writes and appends
  through a `mut` list parameter no longer store the list back after each
  one.
- A list of `int8`, `int16`, `int32`, `uint8`, `uint16`, `uint32`,
  `uint64`, or `float32` values is stored unboxed, and native code reads,
  writes, and appends its elements in place. Native code also runs `as`
  casts between scalar types, integer `&`, `|`, `^`, and `~`, and shifts
  inline, and reads a module constant written as a scalar literal without
  a runtime call. Errors are unchanged. At check size, hashing runs 88%
  fewer instructions, markdown_render 81%, file_io 56%, lzw_compress 55%,
  mini_browser 48%, spreadsheet 44%, and sql_engine 38%.
- `list.sort()` and `list.sort(key = ...)` are a stable merge sort in the
  runtime, so sorting takes O(n log n) comparisons on `aura run` and in
  native builds. They used to be an insertion sort, which took O(n²) and
  made 100,000 elements impractical to sort.
- On `aura run`, reading an element of a list of class instances, enums, or
  other values that could hold an `Array` copies that element instead of
  the whole list, so a loop that indexes such a list is no longer quadratic.
- A list slice `values[a:b]` copies only its elements. It used to step over
  the first `a` elements one by one, so slicing far into a long list cost
  time proportional to `a`. The `mini_browser` benchmark spent 38% of its
  instructions slicing a `list[uint8]` and now spends 1%, and runs 37%
  fewer instructions in all.
- A slice of a list of `int64`, `float64`, or `bool` elements copies the
  elements as the list stores them, so the slice keeps the compact storage,
  instead of building a value for each element.
- A `str` slice whose text before the end is ASCII finds its endpoints as
  byte positions with one fast scan instead of decoding every character up
  to the end, and copies only the result. `text[5000:5010]` of a
  10,000-character ASCII string takes 2,647 instructions instead of 13,336.
- `dict.remove` takes expected constant time instead of time proportional to
  the dictionary's size, and still keeps the order of the remaining entries.
  A removed entry leaves a gap that iteration skips, and the dictionary
  closes its gaps once they make up more than half of its slots, as
  CPython's `dict` does. Both `aura run` and native builds use it. The
  `lru_cache` benchmark spent 46% of its instructions removing dict entries
  and now spends 0.2%, and runs 46% fewer instructions in all.

### Fixed

- A `for` loop over a queue whose registered producer tasks were finishing
  no longer ends early. When a producer sent its last item and finished
  between the loop's receive and its check for running producers, the loop
  ended without that item, on both backends.
- A `for` loop over `text.to_bytes()`, directly or through an unannotated
  local, iterates the bytes. It passed `aura check` and then failed at run
  time with AU4001 "MIR `for` requires a `Range`" on both backends.
- A call in an `if`, `elif`, or `while` condition, or in a `match`
  scrutinee, that borrows a list element, as in `if ready(rows[i]):`, ends
  that loan once the call returns. A body that then wrote the element,
  such as `rows[i][j] = v`, passed `aura check` but failed `aura run` and
  `aura build` with "invalid MIR loan ... overlaps active shared loan".
- A `float32` renders its shortest `float32` spelling in f-strings, `str`,
  and `to_string()`, and inside lists, sets, dicts, tuples, and unions, as
  `print` already wrote it. `f"{x}"` for `x: float32 = 0.1` used to give
  `0.10000000149011612`, the digits of its `float64` widening. A `float32`
  in a class field or an enum payload still renders widened.
- A formatted NaN, as in `f"{x:>6}"`, no longer renders as `-NaN` when
  its sign bit is set, matching `print`.

## VS Code extension 0.7.1 — 2026-10-25

- Bundles language server 0.7.1. The semantic interface version stays 20.
- The language server starts `aura` by the absolute path it found on
  `PATH`, and skips relative `PATH` entries such as `.`, which resolve
  inside the opened workspace.

## 0.7.1 — 2026-10-25 (technical preview)

Aura 0.7.1 fixes the AuraDB slowdowns that 0.7.0 introduced, closes more of
AuraDB's gap to Python, and fixes the findings of the 0.7.0 security review
and bug hunt. It has no syntax or interface changes.

### Security

- Native code probes the stack one page at a time for every function whose
  frame is larger than a page. A frame that big used to move the stack
  pointer past a task stack's single guard page in one step, so deep
  recursion could write below the stack instead of failing.
- `aura build` writes its temporary object files and staged runtime
  library as new files that only the owner can read. On Linux they go in
  the shared `/tmp`, where a path another user created first is now
  refused instead of written through.

### Fixed

- In a native build, when a `with` body traps on a list index, division,
  or integer overflow and an exit then traps too, the body's diagnostic
  stays primary, as the manual says and as `aura run` reports. The exit's
  trap used to replace it.
- When a `with` exit traps, every exit registered before it still runs, in
  its own frame and in its callers' frames, on both backends. The body's
  diagnostic stays primary when the body was already failing. `aura run`
  used to skip the rest of that frame's exits, and a native build ran no
  more exits at all.
- In a native build, a `with` exit no longer moves later in the exit order
  when the body changes its resource. Exits run in reverse registration
  order, as `aura run` runs them, even when a trap unwinds the body.

### Performance

- Native programs no longer copy a whole `list` or `dict` field each time
  they change it when the call also passes a `json.Value` or another
  recursive enum. 0.7.0 read every recursive enum as a type that might hold
  a class instance, so it never lent the field to the call. AuraDB's single
  inserts ran about 8 times slower than on 0.6.0 and its updates about 16
  times slower. Both are back to 0.6.0's speed or better.
- `json.parse` of a source of at most 16 KiB that nests at most 8 levels
  now runs on the calling task instead of waiting for a JSON worker thread.
  Parsing a small document takes about half the instructions, and AuraDB's
  `doc_from_json` benchmark went from 88 ms to 7 ms on Linux. Larger or
  deeper sources still use the JSON codec service.
- Native programs build union values, such as the `None` default of
  `json.dumps`'s `indent`, without decoding the union's type on every call,
  share one name across `Result` and other generic enum values of the same
  type, and copy `(key, value)` pairs and lent class fields with fewer
  allocations. `match own` no longer copies a variant's payload to test a
  pattern that only binds it. AuraDB's equality scans and counts take about
  37% fewer instructions, and opening a 5,000-document database about 56%
  fewer.

## VS Code extension 0.7.0 — 2026-10-25

- Bundles language server 0.7.0. The semantic interface version stays 20.
- The language server offers semantic highlighting, inlay hints with the
  inferred type of each unannotated local and loop variable, highlighting of
  the other uses of the name under the cursor, quick fixes that apply
  compiler-suggested edits or prefix an unused local with `_`, workspace
  symbol search, and go-to-implementation from a trait or type to its
  `impl` blocks.
- The VS Code extension adds **Aura: Run File**, **Build File**, **Test
  File**, and **Run Workspace Tests**, a Run button in the editor title, and
  a **▶ Run** lens above `def main`. Each saves the file and runs `aura` in
  an integrated terminal.
- The VS Code extension finds `aura` in `~/.local/bin`, `~/.cargo/bin`,
  `/opt/homebrew/bin`, and `/usr/local/bin` when VS Code does not see it on
  `PATH`, as when VS Code starts from the Dock. It adds an
  `aura.compilerPath` setting and an **Aura: Restart Language Server**
  command, and warns once when it cannot start the compiler or the compiler
  speaks another editor interface version. It used to fall back silently to
  keyword-only completion. Untitled Aura files get language features too.
- The VS Code extension treats the inside of f-string braces as code, so
  suggestions appear there as you type. VS Code used to treat it as string
  text, where it turns suggestions off.

## 0.7.0 — 2026-10-25 (technical preview)

Aura 0.7.0 generates native code with LLVM 22, which replaces Cranelift.
Native calls, strings, `dict`, `set`, list appends, and record reads run
faster. On the Linux measurement host, all six phase 2 benchmark programs
meet their instruction-count targets against Rust. `aura build` writes a
large program as parallel codegen units. `sum`, `any`, `all`, `min`, and
`max` reduce collections, and the editor gains semantic highlighting,
inlay hints, and Run commands.

### Breaking changes

- `sum`, `any`, and `all` are builtin function names, so a top-level
  function with one of those names is rejected with `AU2007`. Rename it.
  Methods and local variables with those names are unaffected.
- The native cache format is `aura-native-cache-v10`, so programs cached
  by earlier versions rebuild once.
- Building `aura` from source needs LLVM 22's static libraries.
  `scripts/install-llvm.sh` installs them. `AURA_NATIVE_CODEGEN`, which
  chose a code generator in source builds, is ignored.

### Added

- `sum(values)`, `any(values)`, and `all(values)` reduce a `list[T]`,
  `set[T]`, `Span[T]`, or `Range`. `sum` also takes an `Array[T]`. `sum`
  adds left to right with checked arithmetic and gives zero for an empty
  collection. `any` and `all` stop at the first element that decides them.
- `min(values)` and `max(values)` return the smallest or largest element of
  the same collections. An empty list, set, span, or `Range` stops the
  program with `AU4001`.
- `min` and `max` take two or more numbers of one type, as in
  `min(3, 1, 2)`.

### Changed

- `aura build` and `aura run --backend direct` generate native code with
  LLVM 22 instead of Cranelift. Cranelift is removed. `aura` links LLVM
  statically, so the release `aura` is about 66 MB. The Linux `aura`
  loads `libstdc++.so.6`, `libz.so.1`, and `libzstd.so.1` besides glibc.
  On macOS it loads only system libraries.
- A cold build of a larger program takes longer than with Cranelift: the
  reference agent builds in 0.96 s instead of 0.79 s on the Linux x86-64
  measurement host. Hello world builds in about 0.4 s on both.
- `aura build` splits a large program into codegen units and has LLVM
  optimize and write them on parallel threads. That halves the reference
  agent's cold build, from 1.91 s to 0.96 s. Small programs stay one unit
  and build exactly as before. The executable is the same on every build.
- Editor analysis warns `AU5001` about a local that nothing reads. VS Code
  fades it. A name that starts with `_` and a `with` binding are exempt.
  `aura check` does not report it.
- `aura mir` prints built-in calls on files, sockets, processes,
  `random.Rng`, numbers, `Duration`, `str`, queues, tasks, lists, dicts,
  sets, and arrays, the private reads, writes, slices, and span operations
  that indexing and iteration lower to, and named built-in calls such as
  `print`, `range`, and `fs.exists`, as resolved `Runtime` calls instead of
  member or named calls, with `int64` f-string parts marked `Int64`.
- `aura mir` prints each module's `ownership` and a `copy` mark on each
  class and enum. A class or enum is marked when its values need no drop.
- Lowering states ownership in MIR, so `aura mir` shows `Explicit`, a
  `Retain` before each instruction that consumes a value another local
  still needs, and a `Release` where each value dies. `try` lists the
  locals its error edge releases. A retain whose release follows the
  value's last use becomes a move, so `aura mir` shows `MovePlace` there.
- Both backends check the ownership an explicit module states and refuse
  MIR that releases a value twice, uses it after a release or a move,
  releases it on only some paths, or releases it under a loan or a
  cleanup. Native emission gives MIR that states no ownership the
  ownership pass first. `aura run` skips the pass, so its startup time is
  unchanged.
- Native code carries out the ownership MIR states. Each value dies where
  MIR releases it instead of when its function returns, a last use moves
  the value instead of retaining it, and a `try` error edge releases what
  its list names. A match that covers every variant traps on its
  impossible fall-through.
- `aura mir` shows lending: a call that reads a field or a selected
  element without keeping it gets a `Lend` that moves the value into a
  temporary and an `EndLend` that moves it back, instead of a copy.
  Native code lends only where MIR does, and makes each `Retain` where MIR
  states it.
- `aura mir` shows the check each numeric operation makes as its `trap`:
  `None`, `Overflow`, `DivisionByZero`, `DivisionByZeroOrOverflow`, or
  `Runtime`. A loop's element read that `IndexInRange` proves shows as
  `IndexUnchecked` or `IndexScalarUnchecked`, its index advance as trap
  `None`, and its element loan as `checked: false`. Native code makes the
  checks MIR names, and refuses MIR with a wrong trap or an unchecked read
  that no `IndexInRange` covers. Emitted code is unchanged.
- `aura mir` shows each built-in call's arguments in parameter order,
  without names. An optional argument the call leaves out shows as its
  default: a constant such as `None`, or a `Default` operand such as
  `Default(StdioNull)` for `process.Supervisor.start`'s `stdin`. Both
  backends refuse a built-in call whose arguments are missing, extra,
  named, or a default that is not their parameter's.
- `aura mir` shows the type arguments of each call to a generic function
  as `type_args`. Native code refuses a call whose type arguments do not
  name its callee's type parameters, and so does the interpreter for MIR
  with explicit ownership. Emitted code is unchanged.
- `aura mir` shows what each member call runs as `dispatch`: the method's
  function, one arm for each member of a union receiver, or the candidate
  types a generic receiver picks from at run time. A `try` names the
  `From` method that converts its error as `from`, and each `with` cleanup
  names its `close`, `__exit__`, or runtime close as `callee`. Native code
  refuses MIR that names another callee or none, and so does the
  interpreter for MIR with explicit ownership. Emitted code is unchanged.
- Debug builds of the direct runtime stop a task that releases a value it
  does not own.
- `AURA_RUNTIME_STATS=1` also reports `retains`, `releases`, and `clones`:
  how often the direct runtime retains, releases, and copies a boxed value.
  The interpreter reports zero for them.

### Performance

- Native code moves a value into its last use instead of retaining it and
  releasing it later. The run-pass fixtures make 7% fewer retains.
- Native code keeps the result of a trait method called on a bounded
  generic receiver, such as `item.total()` for `T: Totals`, as its declared
  type instead of a boxed value. Arithmetic and printing on it no longer go
  through the runtime's boxed helpers. `Queue.get_or` results do the same.
- `aura build` reuses the runtime archive's recorded digest while the
  archive file is unchanged, instead of hashing all 62 MB of it on every
  build. A repeat build of hello world on Linux drops from 0.66 s to
  0.35 s. The first build after the runtime changes still hashes it once.
- The native cache identifies the runtime archive by its BLAKE3 digest
  instead of SHA-256, which hashes it in about 16 ms instead of 340 ms.
  A first build of hello world into an empty cache on Linux drops from
  about 0.75 s to 0.45 s. The new cache format rebuilds programs cached
  by earlier versions once.
- Native code records each Aura call in its task's frame stack itself. It
  calls the runtime only to grow the stack, to raise the depth limit, or
  while mutable sinks or returned views are pending. `fib(30)` runs in 115
  million instructions instead of 484 million with LLVM, and in 211 million
  instead of 523 million with Cranelift. Traces, task ancestry, and the
  limit of 256 nested calls are unchanged.
- Native code retains and releases a value in place when the value is
  confined to its thread and the running task owns it. Each task keeps the
  values it owns in a list linked through their headers instead of a hash
  map, so a task that fails or is cancelled still frees every value it
  held. A freed value box goes to a small per-thread cache that the next
  box reuses. With LLVM, `dict_build_get` runs in 765 million instructions
  instead of 935 million, and `record_field_reads` in 571 million instead
  of 690 million.
- `match table.get(key)` on a `dict` no longer builds a `Lookup` in
  native code when the match only unpacks the found value. It keeps the
  found value's box and tests it for null. A payload read into an
  integer or `bool` local is read in place, and unboxing an integer no
  longer copies the value first. Enum variants share their names instead
  of copying them, and a type tag is decoded once per program instead of
  looked up on every use. An f-string that starts with an `int64` builds
  its text in one buffer. With LLVM, `dict_build_get` runs in 398
  million instructions instead of 765 million, and `record_field_reads`
  in 233 million instead of 571 million. Error messages are unchanged.
- A `for` loop over a `list[str]` compares each element with a `str`
  literal in generated code once the runtime has recorded where the
  elements lie. It compares the lengths first and the bytes only when they
  match. With LLVM, `string_list_scan` runs in 33 million instructions
  instead of 129 million. Literal text that is all ASCII is no longer
  validated as UTF-8 on every use, and an element compared with a `str`
  value skips the general comparison.
- `dict` and `set` hash an integer, float, bool, or `str` key with one
  write to the keyed SipHash hasher. Integers of different widths still
  hash alike when their values are equal. An insert hashes its key once.
  `add` and `in` on a `set[int64]`, and `get` and `in` on a dict with
  `int64` keys, pass the key without a box. With LLVM,
  `set_insert_contains` runs in 59 million instructions instead of 135
  million, and `dict_build_get` in 349 million instead of 376 million.
  Iteration order is unchanged.
- `append` on a `list[int64]`, `list[float64]`, or `list[bool]` stores
  the element in generated code while the list has room, and calls the
  runtime only to grow it. With LLVM, `int_list_sum` runs in 16 million
  instructions instead of 42 million, 1.2 times Rust.
- A `dict` lookup whose found value is only matched or read into a
  scalar borrows the stored value instead of copying it. The runtime
  also tests short variant names a word at a time, keeps each literal
  name it decoded even when two literals hash alike, and `map[key] =
  value` no longer boxes a unit result. With LLVM, `record_field_reads`
  runs in 135 million instructions instead of 227 million, 3.8 times
  Rust.

### Fixed

- Editor analysis survives a statement that fails to check or parse. It
  takes that statement out, checks the rest of the file again, and reports
  each independent error, so hover, go-to-definition, references, rename,
  and the outline keep working. It used to stop at the first error and drop
  every symbol occurrence in the file, and a syntax error emptied the
  outline. A header missing its colon, as in `if ready`, is read as if the
  colon were there.
- Completion works with errors elsewhere in the file, after `import ` and
  `from ` with builtin modules and sibling `.au` files, after `case Color.`
  with the enum's variants, and for a member name typed without the `.`
  trigger, as in `s.up` or `Array[int32].from_`.
- A local binding shadows a builtin function name. Calling a local function
  value named `min` or `sum` now calls that value instead of the builtin.
- A direct runtime helper that takes a boxed value, such as `append`,
  copies the value when another reference still holds the box. It used to
  empty the box under the other reference.
- Building the same program twice produces the same native object. Native
  code used to release a function's values at return, and declare some
  callees, in hash map order, which changed from one build to the next.
- A method a program implements on a number for an `Array` argument, such
  as `factor.mul(values)` from `impl Scale[Array[float64], Array[float64]]
  for float64`, runs the program's method in native code. Native code used
  to run the built-in `Array` product instead, so the two backends printed
  different results.
- A class can declare a method named like a container operation, such as
  `append`, `clear`, `insert`, `pop`, or `sort`, next to a field that
  holds a function. Both backends used to reject a call of the field after
  a call of the method, with `no authoritative callable contract`.
- A program can call its own function named `list`, `dict`, `set`, or
  `Queue`. Lowering used to give such a call no result type, so both
  backends rejected the program.
- Completion offers the locals in scope while a name is still being typed,
  including inside f-string braces such as `f"Limit: {li}"` or an empty
  `{}`. The compiler used to reject the unfinished name, so the editor fell
  back to keywords and top-level names only.
- Completion inside a call offers the parameter names that earlier
  arguments have not bound yet, as `denominator=` for
  `is_divisible(4, de`, ranked first in VS Code. Locals and parameters now
  show with the variable icon instead of plain text.

### Documentation

- The manual and tutorials now show that `{}` is an empty set when the
  expected type is `set[T]`, as in `seen: set[int32] = {}`. The checker
  already accepted this form; the docs said an empty set needed
  `set[T]()`.

## VS Code extension 0.6.0 — 2026-10-21

- Bundles language server 0.6.0, which speaks semantic interface version 20.

## 0.6.0 — 2026-10-21 (technical preview)

Aura 0.6.0 adds typed JSON codecs and schemas. A class or enum derives
`json.Codec` and its JSON Schema from one bodyless `impl`. Module-level
functions take decorators, and native calls, list loops, strings, `dict`,
and `set` run faster.

### Breaking changes

- The semantic interface schema is version 20. Tools that pin the schema
  must update.
- The native cache format is `v8`. Cached executables rebuild once.

### Added

- A generic function can call a trait's associated method through its
  bounded type parameter, as in `T.parse(text)` for `T: Parse`.
- Trait names can be module-qualified in implementations, bounds, and
  supertraits, as in `impl shapes.Make for Gadget`.
- The `json.Codec` trait, `json.DecodeError`, and the generic
  `json.encode`, `json.decode`, `json.decode_text`, and `json.schema`
  functions.
- `impl json.Codec for Name` with no body derives `encode`, `decode`, and a
  JSON Schema for a class or enum. An enum without payloads encodes as the
  variant name, and any other enum as an object tagged by `"type"`. A field
  can hold a union whose members have different JSON kinds, such as
  `int64 | str`. `AU2046` reports what cannot be derived.
- A class, enum, or field docstring becomes the `description` in its derived
  JSON Schema.
- Decorators on module-level functions. `@traced` above `def fact` binds
  `fact` to `traced(fact)`, a `Callable[def(...) -> R]` constant. Decorator
  expressions evaluate top to bottom and apply bottom to top, and a
  recursive call goes through the decorated binding. `AU2047` reports a
  decorator on a generic function, on `main`, on a function with a
  parameter default or view result, or a decorator line with no function
  after it.
- A module member that holds a shared callable can be called as
  `tools.run(3)`.
- Generic decorators. `def traced[A, R](f: own Fn[A, R]) -> Fn[A, R]`
  infers `A` and `R` from each function it decorates. A generic decorator
  factory such as `@retry(3)` takes the rest of its type parameters from
  the decorated function.
- A generic callable alias packs or adapts a value with its type arguments
  written out, as in `Fn[int64, str](lambda args: f"{args}")`.
- `factory(...)(args)` infers a generic factory's type parameters from
  `args` and the expected result when the factory's own arguments leave
  them open.

### Changed

- The reference tool runner in `examples/agents/tool_runner` is version 2.
  It uses derived codecs and schemas for tool calls and a generic
  `@traced` decorator on each tool. It links the JSON library, so its
  release executable is 1,915,000 bytes on Linux x86-64 and 1,792,816
  bytes on macOS arm64, and the size gate records those baselines.
- A native executable checks at startup that its runtime matches the value
  layout the compiler read lists with. A mismatch stops the program with
  "this executable was built for a different Aura runtime; rebuild it with
  `aura build`".

### Performance

- A native call enters its frame from one static record per function and
  finds its task state without a map search. Naive recursive `fib(30)` went
  from 129.3 ms to 34.7 ms on Linux x86-64, about 8 times the Rust
  reference. Frame records, the call depth limit, and traces are unchanged.
- A shared `for` loop over a local list of `str`, `list`, `dict`, or `set`
  values reads each element in place when the body only compares it with
  `==` or `!=`, calls `len()` on it, or calls `get(key)` on a `dict`
  element. Such a loop copies no element. On Linux x86-64,
  `string_list_scan` went from 115.0 ms to 32.8 ms and
  `record_field_reads` from 149.9 ms to 122.9 ms.
- Native code reads a list's length and its `int64`, `float64`, and `bool`
  elements inline, with one bounds check, and appends those scalars without
  a box. `int_list_sum` runs 106,060,271 instructions instead of
  444,958,513, and went from 47.3 ms to 23.9 ms on Linux x86-64.
- A shared `for` loop over a list or a span reads each element without a
  bounds check and advances its index without an overflow check.
  `int_list_sum` runs 78,654,607 instructions instead of 106,060,271.
- Native code reads an element of a one-dimensional `Array` indexed by an
  `int64` inline. A loop reading 2,000,000 `float64` elements by index went
  from 367 ms to about 10.8 ms on Linux x86-64.
- `int32` and `int64` Array arithmetic and `sum()` run on machine integers
  in blocks, mostly as vector code, and still report the first overflowing
  flat index. Adding two one-million-element `int64` arrays
  takes about 0.9 ms instead of 37 ms, and an `int32` `sum()` of one
  million elements under 0.1 ms instead of 39 ms.
- A list whose elements are all `int64`, all `float64`, or all `bool` values
  stores them unboxed: 8 bytes per `int64` or `float64` element and 1 byte
  per `bool`, instead of 112. Native code reads them in place.
  `int_list_sum` went from 21.0 ms to 9.5 ms on Linux x86-64, about 4.1
  times the Rust reference.
- Native code builds an f-string in one string instead of one string per
  part, and writes `int64` parts without a box. It looks up a literal `str`
  key in a `dict[str, V]` and tests an `int64` for membership in a
  `set[int64]` without a box. It also skips the bounds check when a `for`
  loop lends an element it has already checked, and a repeated type tag on
  the same value. On Linux x86-64, `dict_build_get` went from 322.4 ms to
  89.3 ms, `string_list_scan` from 35.7 ms to 14.1 ms, `set_insert_contains`
  from 39.6 ms to 18.0 ms, and `record_field_reads` from 127.3 ms to
  84.4 ms.

### Fixed

- `aura fmt` wrote `@property` as `@ property` and could separate a marker
  from its method with blank lines.
- On the direct backend, a callable stored in a module constant that
  returned another callable could crash or leak when called.
- A `view` or a `for x in mut` element used inside a later `while` or `for`
  loop failed to compile with `AU4001`, because its loan ended at its last
  use inside the loop body.
- `case j.Value.Object(fields)` after `import json as j` failed with
  `AU2001`. Patterns now resolve a module alias.
- TLS connections use rustls-webpki 0.103.16 and webpki-roots 1.0.10,
  which fix advisories RUSTSEC-2026-0381 and RUSTSEC-2026-0382.

## VS Code extension 0.5.0 — 2026-10-19

- Bundles language server 0.5.0. The semantic interface version stays 19.

## 0.5.0 — 2026-10-19 (technical preview)

Aura 0.5.0 makes native executables smaller and collection-heavy programs
faster, adds `fs.rename` and `fs.File.sync`, and fixes the defects a review
of the release found. Source written for 0.4.1 may need the changes listed
under "Breaking changes".

### Breaking changes

- The checker enforces the documented mutable receiver for
  every file, process, and network resource method. A `close()`, `flush()`,
  or write through a binding from a bare `match`, or through an immutable
  local or parameter, now fails with `AU3003` at check time. It used to
  pass the checker and fail later with `AU4001` "mutates through shared
  loan", or run on the MIR backend for an enum payload. Use `match own` or
  `match mut` for a match binding, and `mut` or `with` for a local.
- `list.get`, `dict.get`, `copy()`, and the other
  operations that duplicate a value reject a collection that holds a file,
  process, or network resource. They fail with `AU3007` "would duplicate
  resource". A resource has one owner, so borrow it with `view` or
  `match mut`, or take it out with `pop` or `remove`.
- `aura build` always uses the direct backend. `--backend auto` and
  `--backend direct` select the same code generator, and a file with no
  entry point fails with `AU2999`.
- The native cache format is `v7`. Executables cached by 0.4.1 rebuild on
  first use.

### Performance

- A native hello world on Linux x86-64 is 927,888 bytes, down from
  5,057,904. User programs link `libaura_runtime.a` in place of the
  compiler archive, and a program links only the host builtins it calls.
  Release archives ship `lib/aura/libaura_runtime.a`, and the installer
  removes the old `libaura_compiler.a`.
- `dict` and `set` are hash-indexed. Building and reading a large `dict`
  went from 18.47 s to 0.31 s in the runtime benchmark.
- `list`, `dict`, and `set` copy their storage on write, so passing or
  storing a collection no longer copies its elements. Summing a large
  `int64` list went from 1.96 s to 0.048 s.
- A value used by only one thread skips its lock.
- On the direct backend, a method call on a collection field, such as
  `self.docs.get(i)` or `for doc in self.docs`, no longer copies the whole
  field. Neither does passing a field such as `self.by_id` to a function
  parameter, or calling a method on an entry reached through `lookup`.
  Each of these used to deep-clone the field or entry on every call, so
  loops over a field were quadratic.

### Library

- `fs.rename(source, target)` renames or moves a file and replaces an
  existing target. `fs.File.sync()` flushes a file and waits until its data
  reaches storage. Together they write a file atomically. See
  `examples/io/atomic_save.au`.

### Fixes

- A function in a dependency package can call builtin modules such as `fs`
  and `json`. It used to fail at run time with `AU4001` "unknown MIR
  function `pkg.fs::exists`".
- A module's private class works when another module calls that module's
  public functions or methods on the MIR backend. Constructing or calling a
  private class there used to fail with `AU4001` "unknown MIR class". The
  native backend was not affected.
- On the direct backend, passing two fields that may name the same object,
  such as `use_two(x.items, y.items)` or `b.overlap(b)`, works. It used to
  fail with `AU4001` "has no field". The same holds for a lent element
  receiver such as `x.order[0].size_with(y.order[0].items)`.
- A nested index assignment such as `d["a"][0] = 5` or `rows[i][0] += 1`
  writes the element. The direct backend used to drop the write, and the
  MIR backend failed at run time.
- An index assignment through a `view mut`, a `match mut` binding, or a
  `for ... in mut` element, such as `inner["q"] = 1`, compiles and writes
  through.
- A `lookup` or `view` loan over a `dict[str, ...]` that ends in both arms
  of an `if` no longer panics the direct backend.
- A function that returns a union parameter of Copy members, such as
  `def echo(v: int64 | None) -> int64 | None`, runs. It used to fail with
  "invalid MIR payload projection".
- `match mut b` works when `b` is a `view mut` alias, and an assignment to
  a view inside the arm writes through.
- `rows[i].sort()` sorts the element in place. It used to panic the
  compiler or fail at run time.
- A lambda can name a module member, such as `lambda x: math.cos(x)`,
  without moving the module into the closure.
- `x = math.nan` binds the constant. It used to fail with `AU3001` "cannot
  move".
- A default argument can name a module constant or an imported module. The
  default resolves names in the module that declares the function. A
  default that names another parameter reports `AU2004` "may not reference
  parameter" in place of `AU2001` "unknown name".
- On the direct backend, an imported module's private class can share a
  name with a root module class and appear in a union. The build used to
  fail with "unsupported value coercion".

## VS Code extension 0.4.1 — 2026-10-16

- Bundles language server 0.4.1. The semantic interface version stays 19.

## 0.4.1 — 2026-10-16 (technical preview)

Aura 0.4.1 fixes defects found after 0.4.0 and removes a shared git cache
location. It has no language or interface changes beyond these fixes.

- A cast of a call result, such as `box.size() as float64`, converts the
  value the call returns. It used to report `AU2002` "result type mismatch".
  A conditional operand, such as `(n if n > 0 else 1) as float64`, also
  works.
- A `match` over a union reports `AU2999` for an or-pattern whose class
  pattern repeats or is covered by an earlier alternative, such as
  `case Circle() | Circle(radius=2):`.
- A union written through a module alias, such as `geometry.Point | None`
  after `import shapes.geometry as geometry`, works in local annotations on
  the MIR backend. `is not None` tests and member access on it no longer
  fail with `AU4001`.
- Git dependencies are cached only under `$XDG_CACHE_HOME/aura/git` or
  `$HOME/.cache/aura/git`. The shared temporary directory fallback is
  removed, because another local user could plant a checkout there. With
  neither variable set, resolving a git dependency fails with a message that
  names them.
- The MIR validator rejects an enum construction whose variant is not
  declared or whose payload count differs from the declaration.

## VS Code extension 0.4.0 — 2026-10-15

- Bundles language server 0.4.0, which speaks semantic interface version 19.
- Format Document runs the compiler's formatter, the same one `aura fmt`
  uses. Set `"editor.formatOnSave": true` under `"[aura]"` to format on save.
  A buffer with a syntax error is left unchanged.
- Hover, completion, and signature help show declaration docstrings.
  Signature help also shows each parameter's `Args:` entry.
- Statement-position triple-quoted strings get the
  `string.quoted.docstring` scope, so themes can color docstrings apart from
  other strings.
- The language server runs the compiler named by `AURA_LSP_AURA_PATH`, or
  `aura` on `PATH`. It runs a compiler from the opened folder only when
  `AURA_LSP_USE_WORKSPACE_COMPILER=1` is set. The extension does not run in
  untrusted or virtual workspaces.
- Hover, go-to-definition, diagnostics, document symbols, and completion
  map compiler byte offsets to editor positions. Non-ASCII text earlier on a
  line no longer shifts their results.
- Saving, creating, or deleting an `.au` file refreshes the diagnostics and
  hover of every open file that imports it.
- An open file is checked against the unsaved text of the other open Aura
  files.
- Go-to-definition and the outline select the declared name, such as
  `helper` in `def helper()`, instead of text from the `def` keyword.
- Pressing Enter with several cursors places each cursor on its own new
  line.

## 0.4.0 — 2026-10-15 (technical preview)

Aura 0.4.0 adds class initializers, typed context managers, `Span[T]`
slice views, read-only properties, a `Display` trait, structural patterns,
and docstrings. `aura fmt` reflows code, and `aura doc` generates API pages.
Source written for 0.3.6 may need the changes listed under "Breaking
changes".

### Security

- The language server no longer runs `target/debug/aura`,
  `target/release/aura`, or `cargo run` from the opened folder unless
  `AURA_LSP_USE_WORKSPACE_COMPILER=1` is set. Before, opening an `.au` file
  in a cloned repository could run a program that repository supplied. Set
  `AURA_LSP_AURA_PATH` or put `aura` on `PATH` instead.
- The installer script runs only after the whole script has downloaded, so a
  cut-off `curl ... | sh` installs nothing.
- The HTTP runtime rejects a `Content-Length` or chunk size with a sign, such
  as `+5`. Only digits are valid, so Aura agrees with proxies on where a
  message ends.

### Breaking changes

- The semantic interface schema is version 19. Initializers and context
  managers change what a class contract means. Tools that pin the schema
  must update.
- `Span` is a reserved built-in type name. A class, enum, or alias named
  `Span` reports `AU2002`.
- A class that declares `def __init__(self, ...)` is constructed through
  that initializer. Its class call takes the initializer's parameters, and
  the field-based constructor is gone for that class. Calling `__init__` as
  a method or using it as a value reports `AU2005`. A malformed initializer
  or an `__init__` in a trait reports `AU2016`.
- `with` accepts a context manager by shape. A class with `__exit__` uses it
  and ignores `close`. A class with `__enter__` runs it before the body. A
  `__enter__` or `__exit__` of the wrong shape, or a `with` item that is not
  a manager, reports `AU2017`.
- A tuple, list, set, or dictionary literal moves its non-copy elements in
  every position. A later use of the moved name reports `AU3001`, as in
  `print((pair, 2))` followed by `print(pair)`. Such a program passed
  `aura check` and trapped at run time.
- Reading a list inside its own `for x in mut items:` loop reports `AU3002`.
  Read through the loop binding, or read the list before or after the loop.
- `aura fmt` reflows code to an 88-column layout with two blank lines
  between top-level declarations. Running it on existing files changes most
  of them, so `aura fmt --check` fails until the code is reformatted once.
- `aura complete` reads its character position as a UTF-8 byte offset, the
  same unit as the columns `aura analyze` reports.

### Language

- **Span views.** `view part = values[a:b]` lends a range of a list as a
  `Span[T]` without copying. `view mut part = values[a:b]` lends it for
  writing. A span supports indexing, iteration, `in`, `==`, `len`, `index`,
  `count`, `reverse`, `sort`, `swap`, `fill`, and `to_list`. An invalid
  range or position traps with `AU4003`.
- **Span evaluation.** A span evaluates its base, start, and end once each,
  in that order. `view alias = part` reborrows a span with the same range.
- **Span parameters.** A `Span[T]` or `mut Span[T]` parameter accepts a
  slice, a whole list, or another span, as in `total(values[1:3])`.
- **Returned range views.** A function can return a range of a list
  parameter with `-> view Span[T] from values`. Bind the result with `view`
  or `view mut`. Any other use reports `AU3010`. The call evaluates its
  origin argument once, so `middle(rows[i()])` covers the row the call used.
- **Union-parameter borrowing.** A bare union parameter such as
  `str | None` borrows a member argument for the call. A local, field,
  list element, dictionary entry, loop binding, or view works, and nothing
  is copied. A `mut` union parameter still needs the exact union type, and
  other arguments report `AU2010`.
- **Class initializers.** `def __init__(self, ...)` gives a class call its
  own parameters, with defaults and keyword-only parameters. Field defaults
  run before the body. The checker proves that every field is set before it
  is read, before `self` is used as a whole, and on every path out. A
  violation reports `AU3012`. A trap or cancellation during an initializer
  drops the fields already set, exactly once.
- **Typed context managers.** A class is a context manager when it declares
  `__exit__(mut self)` returning `None` or `Result[None, E]`. An optional
  `__enter__(mut self)` returns `None` or a view of `self`, and the `with`
  name then binds that view. A class with only `close(mut self) -> None` is
  a manager too, and generic classes qualify.
- **Multi-item `with`.** `with a = A(), b = B():` enters items left to
  right and exits them in reverse. Later items can use earlier bindings.
- **Result exits.** An `__exit__` that returns `Result` acts like `try` on
  the normal paths out of the body. Under a trap, its error becomes a note on
  the trap diagnostic. Under `try` propagation or cancellation, it is
  dropped. Exits run with cancellation still pending.
- **Trailing commas.** Every comma-separated list closed by `)`, `]`, or `}`
  accepts one trailing comma. A list without a closing delimiter still
  rejects one.
- **Parenthesized imports.** `from module import (a, b as c,)` can span
  several lines.
- **Text methods.** `str` gains `trim_start`, `trim_end`, `split_once`,
  `rsplit_once`, `lines`, `split_whitespace`, `find`, `count`, and
  `repeat`. An empty separator for `split_once` or `rsplit_once`, an empty
  `count` text, or a negative `repeat` count traps with `AU4003`. A `repeat`
  result above 64 MiB traps with `AU4005` before it allocates.
- **Byte search.** The `bytes` module gains `starts_with`, `ends_with`, and
  `find`. They compare raw bytes, and `find` runs in linear time.
- **Display.** Every module sees a prelude `Display` trait with
  `def display(self) -> str`. Implement it for a class or enum the module
  declares. `print`, `str(value)`, f-string fields, and nested rendering
  then call `display`. A module's own item named `Display` shadows the
  prelude trait. Invalid implementations report `AU2043`.
- **Display formatting.** An f-string field with a `Display` value accepts
  fill, alignment, width, precision, and `s`. Other format flags report
  `AU2002`.
- **Atomic `print`.** `print` renders its whole line before it writes. If a
  `display` call traps, that `print` writes nothing.
- **Read-only properties.** `@property` on the line before a shared method
  makes it a getter that reads like a field, as in `reply.total_tokens`. A
  getter has no parameters and returns an owned value other than `None`.
  Invalid getters report `AU2044`. Assignment, `mut` use, views, and call
  syntax on a property report `AU2045`. Any other decorator reports
  `AU2005`.
- **Tuple rest elements.** `*name` or `*_` in a tuple pattern or unpacking
  target covers the leftover positions, as in `head, *tail = triple`.
  Misplaced or extra rest elements report `AU2041`.
- **Sequence patterns.** A bare `match` on a list accepts patterns such as
  `[]`, `[only]`, and `[first, *rest]`. A named rest binds an owned list
  slice. `match mut` and `match own` reject sequence patterns with `AU2041`.
- **Class patterns.** `Point(x=0, y=y)` matches a class value or a union
  member class and tests the named fields. `match own` moves the fields out.
  Invalid class patterns report `AU2040`.
- **Generic class patterns.** Over a union, `Box()` matches every
  specialization of `Box` in the union. A tested field whose type differs
  between those specializations reports `AU2040`.
- **Docstrings.** A triple-quoted string as the first statement of a module,
  class, enum, trait, function, or method documents it. A triple-quoted
  string on the line after a field documents the field. Docstrings produce
  no code. A misplaced triple-quoted string in a class, enum, trait, or
  `impl` body, or documentation over a size limit, reports `AU2042`.

### Tooling

- **Formatter.** `aura fmt` is a token-based formatter. It applies
  four-space indentation, operator and comma spacing, blank-line rules,
  88-column bracket reflow, and magic trailing commas. Comments and literal
  text are kept exactly. The output must lex to the same tokens and parse,
  or the file is left unchanged. A parenthesized lambda keeps its
  parameters together and never gains a trailing comma.
- **Analysis dependencies.** `aura analyze` reports a `dependencies` array
  with every source file the check read. A failed check keeps the files it
  read before the failure.
- **Unsaved buffers.** `aura lsp` accepts an optional `overlays` array of
  `{"path", "source"}` objects. The compiler reads that text in place of the
  named files.
- **`aura fmt --stdin`.** Formats standard input to standard output. Add
  `--check` to report without writing.
- **Editor formatting.** The `aura lsp` compiler service has a `format`
  method. The language server offers whole-document formatting with the
  same rules as `aura fmt`.
- **`aura doc`.** Checks each source and writes one API page per module.
  Pages go to standard output or to `--out DIR`, as Markdown or as JSON with
  `--json`. Private declarations are omitted.
- **Hover.** Hover shows declaration docstrings after the signature. A
  span binding hovers as `Span[T]` with its range source. A `with` name
  that binds an entry view hovers as that view. Class hover lists
  `__init__`, and property hover shows the property type and the getter's
  docstring.
- **Completion.** Items carry the first docstring line. Member completion
  lists span members, properties, and the new `str` methods, and omits
  `__init__`. Completion in the `bytes` namespace lists the new byte
  functions. Class completion detail shows the initializer's call shape.
- **Signature help.** A class call shows the initializer's parameters.
  Signature help shows the docstring and each parameter's `Args:` entry.
- **Navigation.** Hover and go-to-definition work on rest, sequence, and
  class pattern bindings, and on class and field names in class patterns.
  Properties appear in document symbols.

### Fixes

- The direct backend released a shared-loan lambda capture twice. Calling
  `lambda [values]: len(values)` and then dropping the closure trapped with
  `AU4001`.
- On the direct backend, passing a borrowed `str | None` to a generic
  `T | None` parameter emptied the caller's string. A later `print(name)`
  printed `None`.
- A `match` expression passed to a borrowed parameter moved a non-copy arm
  place. A later use failed at run time with "unknown MIR place".
- Assigning an element through a whole-list view, as in
  `view mut w = items` then `w[2] = 9`, failed MIR validation.
- An unknown `dict` member such as `get_optional` reports `AU2001` with help
  that points to `get` and `in`.
- TLS connections use rustls 0.23.46, which fixes advisories
  RUSTSEC-2026-0346 through RUSTSEC-2026-0349.
- Field reads, nested fields, method calls, and field writes such as
  `point.x += 10` work on a class value narrowed by `is not None`. This
  includes a module-qualified class such as `geometry.Point | None`. The
  checker reported `AU2999`.
- Moving a non-copy field out of a narrowed union reports `AU3004` with a
  fix. Passing a narrowed field to a `mut T | None` parameter passes MIR
  validation.
- A view of a list element of a returned view, such as
  `view first = rows_of(grid)[0]`, reports `AU3004` and asks for a `view`
  binding first. It failed at run time with `AU4001`.

### Documentation

- A new manual page, Docstrings And API Docs, covers docstring placement,
  `Args:` sections, presentation, `aura doc`, and limits.
- The Classes page covers initializers, definite initialization, properties,
  and context manager classes. The Statements page describes the manager
  protocol, entry views, and `Result` exits.
- Collections has a `Span[T]` section. Enums And Pattern Matching covers
  rest elements, sequence patterns, and class patterns. Generics And Traits
  covers `Display`.
- CLI And Tooling describes the formatter rules, `aura fmt --stdin`,
  `aura doc`, and editor formatting.
- New examples: `collections/span_views.au`, `classes/initializers.au`,
  `classes/factories.au`, `classes/properties.au`,
  `resources/context_managers.au`, `strings/text_parsing.au`,
  `traits/display.au`, `enums/structural_patterns.au`, and
  `modules/documented_api.au`. Tutorials 02, 05 through 11, 14, 16, 17, 22,
  24, and 25 cover the new features.

### Current limits

- `Span[T]` covers `list[T]` only. There are no spans of `str` or `Array`,
  and a method cannot return a span of its receiver.
- A function with a `Span[T]` parameter or result is not a function value,
  and a lambda cannot capture a span.
- An initializer cannot move a field out of `self` or return a `Result`. Use
  a named factory for fallible or alternate construction.
- `match mut` rejects class and sequence patterns, and `match own` rejects
  sequence patterns.
- `aura doc` writes Markdown and JSON, not HTML. Enum variants and `impl`
  blocks have no documentation.
- `aura fmt` cannot break a long expression at a binary operator. A
  statement without brackets may stay longer than 88 columns.
- A view local forwarded from a method's returned view can fail at run time
  with `AU4001` "uses ended loan".
- A union over a module-qualified type, such as `geometry.Point | None`, can
  fail at run time with `AU4001` "union tag test type identity mismatch".
- Duplicate or-alternatives of refutable class patterns over a union are not
  reported as unreachable.
- A cast of a method result, such as `x.m() as float64`, reports "result
  type mismatch".
- A comprehension over `obj.items()` can fail with "cannot move borrowed
  value" or "unknown name".

## VS Code extension 0.3.7 — 2026-10-11

- Bundles language server 0.3.6. The semantic interface version stays 17.

## 0.3.6 — 2026-10-11 (technical preview)

Aura 0.3.6 fixes defects in element and entry views reported against 0.3.5.
It has no breaking changes.

### Fixes

- The direct backend runs a returned view whose path crosses a class field
  between two collection selections, such as
  `return view mut boxes[0].values[-1]`. It trapped with `AU4001: invalid
  element path`.
- `list.set` with keyword arguments works beside a live view of another
  element, in any argument order. The MIR backend rejected the program and
  the direct backend reported `AU2999`.
- A disjoint `set` and the other mutating collection methods accept a
  grouped or field receiver, such as `(values).set(1, x)` or
  `box.values.set(1, x)`, beside a mutable element view. The checker
  reported `AU3002`.
- Dictionary entry views work for every dictionary key type on both
  backends. Float keys, integer keys outside the `int64` range, and enum
  keys failed on the MIR backend, and a returned view with a float key
  failed to compile on the direct backend.
- A view-returning call accepts an integer literal argument that only fits
  its parameter's wider type, such as an `int128` key. The checker reported
  that the literal does not fit in `int64`.

## VS Code extension 0.3.6 — 2026-10-10

- Bundles language server 0.3.5, which speaks semantic interface version 17.
- Completions list `lookup` for lists and dictionaries, and show `Lookup[T]`
  as the result of list `get`.

## 0.3.5 — 2026-10-10 (technical preview)

Aura 0.3.5 completes element and entry views. A list element or dictionary
entry works in place wherever a place is borrowed, a function can return a
view of one, and `for x in mut items:` writes through to the list.

### Breaking changes

- The semantic interface schema is version 17, because returned-view
  contracts can name an element step. Tools that pin the schema must update.
- In a script, a bare `name = value` after the first top-level statement
  declares an immutable top-level local instead of a module constant. It can
  read earlier locals, and closures can capture it. Bindings above the first
  statement are still module constants. A function cannot read a name bound
  after the first statement, and `public name = value` after a statement is a
  syntax error (`AU1101`).
- Mutating a collection while an element or entry view of it is live reports
  `AU3011`, which names the view and the operation. A structural change such
  as `append` or any dictionary assignment is refused, and so is a write to
  the viewed element or through a computed index. A write to a different
  literal position, such as `values[1] = x`, `values[1] += x`, or
  `values.set(1, x)` for a Copy element, is allowed.

### Language

- **Elements in place.** A list element or dictionary entry can be a shared
  or `mut` argument, a method receiver, an operand, a `match` or `match mut`
  scrutinee, or part of a nested selection such as `bump(grid[i][j])`. Writes
  through a `mut` argument or mutating receiver land in the collection.
  Moving a non-copy element out is refused with `AU3005`, and the message
  suggests a `view` first.
- **Returned element views.** A function can return a view of one element or
  entry of its origin: `return view items[i]`, `return view mut table[key]`,
  or a field inside the element. The index or key is evaluated once in the
  callee, and an invalid one traps there with `AU4003`. The caller's view
  holds the whole collection while it is live. A returned view of an element
  argument, such as `view name = label(users[0])`, reaches the element.
- **`lookup`.** Lists and dictionaries gain `lookup`, which views an element
  in place when it may be missing. Write `match items.lookup(i):` or
  `match mut table.lookup(key):` with `case Lookup.Found(item):` and
  `case Lookup.Missing:` arms. Nothing is cloned, so it works for any element
  type. `lookup` is valid only as the subject of a `match` statement.
- **Mutable iteration.** `for x in mut items:` binds each element as a
  mutable element view, so a write lands in the list immediately. Non-Copy
  elements are not cloned and written back. A nested element such as
  `for x in mut grid[1]:` can be iterated.
- **Owned bindings.** A binding introduced by a consuming form is a mutable
  place: the element of `for value in own values:`, every leaf of its tuple
  target, and a `match own` payload or type-pattern binding.
- Reading `users[1]` while a mutable view of `users[0]` is live is allowed.
  Literal positions and keys are disjoint.
- Narrowing applies to top-level script bindings on both backends, including
  module constants such as `value: int64 | None = 5` followed by
  `if value is not None:`.

### Fixes

- Iterating a nested element with `for x in mut grid[1]:` failed with an
  internal MIR error.
- A view whose last use is inside an `if`, `else`, or `match` branch that
  then leaves the loop with `break`, `continue`, or `return` failed with
  "ends inactive loan".
- The direct backend stopped with "does not know dynamic method" on a method
  call on a field reached through an element view, such as
  `team.members.append(name)` after `view mut team = teams[0]`.
- The direct backend refused a narrowed read of a top-level script binding.
- A `match` with type patterns over a union-valued element view, such as
  `view v = labels["name"]` then `match v: case str as text:`, failed MIR
  validation.
- Every `aura` code block in the documentation compiles. Seventeen broken
  examples were corrected.

### Current limits

- Slice views and `Span[T]` are not implemented. A slice in value position
  is a fresh owned list.
- A non-copy value cannot be borrowed into a union parameter (`AU2010`).
  Pass an owned value or a clone.

## VS Code extension 0.3.5 — 2026-09-22

- Bundles language server 0.3.4, which speaks semantic interface version 16.
- Adds signature help, find references, and rename with a prepare step. Rename
  refuses an edit that would change which binding a name refers to.
- Highlights union types, `type` aliases, `|`, the contextual `is`, `Callable`,
  and stored view contracts in type positions.

## 0.3.4 — 2026-09-22 (technical preview)

Aura 0.3.4 adds union types, complete callable contracts, element and entry
views, and a faster direct backend. It removes `Option[T]` in favour of
`T | None`. Source written for 0.3.3 that uses `Option` needs the changes
listed under "Breaking changes".

### Breaking changes

- `Option[T]`, `Option.Some`, `Option.None`, and the `T?` suffix are gone.
  Write `T | None` instead. `Option[int64]` is now an unknown type and `T?` is
  a parse error. You may declare your own enum named `Option`.
- `list.get`, `dict.get`, and `dict.remove` return the new `Lookup[T]` enum,
  with `Found(value)` and `Missing`.
- `Queue.get_or_none` and `Task.result_or_none` are renamed `poll`. They
  return the new `Poll[T]` enum, with `Ready(value)` and `Unavailable`.
- Every other optional library result or parameter is now `T | None`. This
  covers `str.strip_prefix` and `strip_suffix`, `Array.get` and `set`,
  `io.read_line`, `sys.env`, `path.parent`, `file_name`, and `extension`,
  the `json.as_*` and `into_*` accessors, the `json.dumps` `indent`
  parameter, the network `read_*` and `recv*` results, the `cwd` parameter of
  `process.start`, `run`, and `Supervisor.start`, `process.Child.stdin`,
  `stdout`, and `stderr`, and the `wait_or_none`, `read_line`, and
  `read_bytes` results.
- A recursive optional class field is written `next: indirect Node | None`.
- A callable value must match its destination's complete contract, including
  parameter names, keyword-only markers, and defaults (`AU2015`). A narrower
  contract needs an explicit alias or callable constructor. The rule also
  applies when the destination is a union such as
  `(def(value: int64) -> int64) | None`.
- `None` prints as `None` in `print`, `str`, f-strings, and containers. It
  used to print as empty text, so `[, 1]` is now `[None, 1]`.
- The semantic interface schema is version 16. Editor caches from older
  versions are rebuilt.

### Language

- **Union types.** `A | B` annotations, `type` aliases, type patterns in
  `match` with exhaustiveness checking, and narrowing after a conditional
  test. Generic code accepts union type arguments. A union is Copy,
  clone-safe, or Transfer exactly when every member is. Equality, hashing,
  and trait calls go to the active member. One handle type plus `None` can be
  an extern C result, passed as a nullable pointer.
- **Complete callable contracts.** Parameter names, keyword-only markers, and
  defaults are part of every function, lambda, and callable type.
  `Callable[...]` and `TaskCallable[...]` store owned callables, and every
  `TaskGroup` start method accepts a stored `TaskCallable`.
- **Method values.** `receiver.method` is a closure over the receiver,
  `Class.method` is a function value, and `method[T]` fixes a generic
  method's type arguments. A stored callable may return a view of one named
  parameter, such as `def(pair: Pair) -> view str from pair`.
- **Element and entry views.** `view name = items[i]`,
  `view mut name = table[key]`, and projections such as
  `view mut visits = users[i].visits` bind one list element or dictionary
  entry in place. The index is evaluated once, and a missing position or key
  fails there with `AU4003`. Two views of different literal positions or keys
  can coexist. A computed index, or a structural change such as `append`,
  conflicts with every element view (`AU3002`).
- **Field access through an element.** `users[i].visits` reads the field in
  place, and `users[i].visits = 5` or `+= 1` writes it in place.

### Performance

- Unions and callables are inline values on the direct backend. A union is
  one tagged value, and a callable is four words with up to three words of
  captures inline, so calls, moves, and copies allocate nothing. A larger
  closure environment takes one checked block, and failure to allocate it is
  `AU4005`. A callable is boxed only where it leaves generated code: a
  container, a task start, or a runtime helper.
- Cranelift now optimizes for speed.
- Release builds use fat LTO, one codegen unit, and stripped symbols. On the
  measured arm64 macOS host the compiler is 29.35% smaller than
  `v0.3.3-preview`, and the hello and worker executables are 93.29% and 84.54%
  smaller. The Performance chapter has the byte counts.
- Shared `float32` and `float64` Array elementwise kernels and scalar
  broadcasts are vectorized, with exact reductions, division traps, and
  integer modes unchanged. On a quiet host, clean detached addition falls from
  1.244818 ms to 0.249473 ms, within 1.0065x of Rust.
- The `fib`, `int32`, and `int64` benchmarks improve by 19.06%, 20.56%, and
  15.69% at the median.
- The program entry runs on a 16 MiB stack. A task whose stack cannot hold
  another call fails with `AU4005` instead of crashing. Child tasks default to
  768 KiB.
- `AURA_RUNTIME_STATS=1` reports union boxes, closure environments, runtime
  boxes, and callable overflow allocations on standard error.
  `AURA_NATIVE_KEEP_SYMBOLS=1` keeps symbols in native binaries for profiling.

### Tooling

- The CLI and language server add signature help, references, and rename.
- Editor analysis resolves type aliases and packed `Callable` calls.
- `examples/agents/tool_runner/` is a maintained reference package: a tool
  registry with typed JSON requests and results, typed errors, retry, Queue
  streaming, and resource cleanup.
- The benchmark lanes gain pinned Rust baselines, and every Aura source under
  `benchmarks/` is checked by the CLI tests.

### Fixes

- A `match` on a trait method call through a union receiver no longer panics
  the compiler.
- Reading a trait bound's method as a field of a type-parameter value is
  refused with `AU2005` instead of trapping at run time.
- A stored `TaskCallable` target must be Transfer in every argument slot, and
  a target that returns a view of its arguments is refused (`AU3008`).
- Generic enum inference, imported type arguments, parenthesized specialized
  constructors, loop-guard narrowing, union values meeting trait bounds,
  method binding through a Copy view, and `control.retry` with a packed
  worker all work as documented.
- A bare tuple is refused as a trait implementation target.
- In a top-level script, assigning through a view (`view mut second =
  pair[1]` then `second = 7`) writes through the view. It used to be read as
  a new module constant and refused with `AU3004`.
- A view of an immutable top-level binding is refused with a clear `AU3004`
  message. The binding is a module constant, which has no place to lend; bind
  it with `mut` or inside a function. It used to pass the checker and then
  fail as an internal MIR error.
- `rustls` is 0.23.45, which addresses RUSTSEC-2026-0285.

### Current limits

- A list element or dictionary entry cannot yet be a `mut` argument, the
  receiver of a mutating method, or the result of `return view`. Bind it with
  `view mut` first.
- A nested index in one expression, such as `grid[i][j]` on a non-Copy
  element, is refused. Take the inner element with a view first.

## VS Code extension 0.3.4 — 2026-09-06

- Added syntax highlighting and snippets for shared and mutable views,
  returned-view contracts, and explicit shared/mutable/owned closure captures.
- Updated the bundled language server to semantic interface version 6 with
  view-aware diagnostics, completion, hover, go-to-definition, and capture
  provenance.

## 0.3.3 — 2026-09-06 (technical preview)

Aura 0.3.3 is a technical preview feature release of the compiler,
command-line tools, language server, VS Code extension, Manual, Learn track,
tutorials, examples, and installation tooling.

- Implemented ADR-0038 place-based loans and views. `view name = place` and
  `view mut name = place` grant shared or exclusive non-owning access to fixed local,
  parameter, receiver, class-field, and tuple places without copying or moving
  the owner.
- Added inferred last-use lifetimes, reborrowing with parent suspension and
  resumption, immediate mutable write-through, and deterministic cleanup on
  ordinary, early-return, branch, match, and managed-resource exits.
- Added returned-view contracts with `view ... from source`, including methods,
  generic trait dispatch, forwarded calls, and exact runtime handoff of the
  selected fixed projection from one declared origin.
- Added explicit closure loan captures (`[value]`, `[mut value]`, and
  `[own value]`) with repeatability, escape, storage, ownership, and Transfer
  checks that preserve the source place and release each loan exactly once.
- Added stable `AU3010` provenance, overlap, escape, and lifetime diagnostics;
  compiler analysis and editor tooling expose the same place and capture
  information.
- Added explicit MIR loan operations, public serialized-MIR validation, and
  direct-native lowering with forced MIR/direct parity across local, returned,
  reborrowed, and closure-held views. Validation bounds adversarial projection
  expansion before allocation.
- Ratified ADR-0045's binding-test and assertion-introspection checkpoint, and
  formally recorded ADR-0049's positional and named class-pattern deferment.
- Published VS Code extension 0.3.4 with the matching syntax, snippets, and
  compiler-backed semantic behavior.

## VS Code extension 0.3.3 — 2026-08-04

- Added builtin-function highlighting for calls such as `print(...)`,
  `range(...)`, and `len(...)`.
- Preserved member completion inside nested calls and in buffers containing an
  unrelated compiler diagnostic.
- Fixed extension shutdown by registering the language client itself as the
  disposable after asynchronous startup.

## 0.3.2 — 2026-08-04 (technical preview)

Aura 0.3.2 is a technical preview patch release of the compiler, command-line
tools, language server, VS Code extension, Manual, Learn track, tutorials, and
installation tooling.

- Fixed MIR and direct execution of module constants that call list
  algorithms such as `map`, `filter`, and `copy`.
- Fixed module-constant list, set, and dictionary comprehensions by retaining
  their checked closure and comprehension metadata through lowering.
- Added `aura upgrade`, which downloads the maintained installer and upgrades
  the compiler and bundled native runtime in the active install prefix.
- Corrected tutorial ownership, equality, error-conversion, queue-send,
  receiver, networking, numeric-cast, and current-surface guidance.
- Classified and compiler-checked every Aura tutorial fence through the new
  tutorial integrity gate.
- Published VS Code extension 0.3.3 with builtin highlighting, resilient list
  member completion, and correct language-client disposal.

## VS Code extension 0.3.2 — 2026-08-04

- Fixed VS Code and documentation highlighting for f-string interpolations.
  Interpolation braces now receive the standard format-placeholder scope, and
  embedded identifiers and operators are highlighted as Aura expressions
  instead of inheriting the surrounding string color.

## 0.3.1 — 2026-08-04 (technical preview)

Aura 0.3.1 is a technical preview patch release of the compiler, command-line
tools, language server, VS Code extension, Manual, Learn track, tutorials, and
installation tooling.

- Fixed plain and compound reassignment of mutable top-level script locals.
  Module constants that read a script local now receive a focused diagnostic
  explaining initialization order and the valid `mut` or `main` repairs.
- Fixed direct-backend integer `==` and `!=` when a function call supplies an
  `int32` or `uint64` operand. Function-result temporaries retain their declared
  type across ordinary comparisons, reversed operands, comparison chains, and
  assertion introspection, with MIR/direct parity coverage.
- Documented the required language-server request field
  `semantic_interface_version: 5` in the Manual and server package.
- Added Aura file icons to the VS Code language contribution using the
  maintained Aura mark.
- Expanded platform installation guidance, native Aura syntax highlighting,
  AI-agent documentation entry points, the Python fast track, conversions,
  testing guidance, and the systems-language positioning for agents and ML
  infrastructure.

## 0.3.0 — 2026-08-03 (technical preview)

Aura 0.3.0 is a technical preview of the current Python-shaped language,
compiler, runtime, command-line tools, language server, VS Code extension,
Manual, Learn track, tutorials, and examples. It combines static typing,
deterministic ownership, native compilation, structured concurrency, and typed
failure for systems software, ML infrastructure, and agent runtimes.

- Unified collection positions on `int64`: ranges, list indices, slice
  endpoints, enumeration positions, Array coordinates, and concurrent
  source-result indices now compose directly with `len(...)`. Fixed-width
  `int8`, `int16`, `int32`, `uint8`, `uint16`, and `uint32` values widen
  losslessly only at these position sites.
- Standardized owned text and collections as `str`, `list[T]`, `dict[K, V]`,
  and `set[T]`. Collection literals are homogeneous and methods use the
  canonical Python-shaped names with typed ownership and failures.
- Expanded `aura test` with function-level discovery, literal case-sensitive
  `-k` filtering, schema-versioned JSON results, per-case setup and teardown,
  parametrized function-value registration, and deterministic source-order
  reporting. Supported comparison and membership assertions now report the
  two typed operand values on failure while preserving once-only left-to-right
  evaluation and lazy assertion messages.
- Added module aliases with `import ... as ...` and per-name aliases in
  `from ... import ...` declarations. Aliases preserve the target module,
  declaration, type, visibility, and constant-storage identity.
- Added decimal separators, hexadecimal, binary, and octal integer literals;
  fixed-width bitwise operators; checked shifts; and explicit wrapping and
  saturating shift methods. Added right-associative power, exact-type
  `round` and `divmod`, and the scalar `math` functions `floor`, `ceil`,
  `trunc`, `pow`, `exp`, `log`, `log2`, `log10`, `sin`, `cos`, and `tan`.
- Added exact-content triple-quoted strings, single-line raw strings, and a
  closed f-string format grammar covering alignment, fill, signs, width,
  precision, grouping, integer bases, fixed-point, scientific, percentage,
  and text formatting.
- Added Boolean match guards and recursive or-patterns with left-to-right
  probing, one guard evaluation, exhaustive binding checks, delayed owned
  extraction, and mutable writeback on every guard exit path.
- Added eager immutable module constants with dependency-first, source-ordered,
  once-only initialization. Copy values read by value, while non-Copy values
  provide shared access to their defining module's stored value.
- Added root binding patterns, sign-aware zero padding, equality-obligation
  checking across collections, and precise diagnostics for unsupported string
  prefixes. Values without defined equality cannot reach hidden identity
  comparison through membership, list search, sets, or dictionary keys.
- Published coordinated `aura-v0.3.0-preview-*` archives, the 0.3.0 VS Code
  extension, static documentation, and a verified `SHA256SUMS` manifest.

## 0.2.0 — 2026-07-31 (technical preview)

Aura 0.2.0 is the first complete distribution of the implemented
language reference: a typed Python-shaped source language, deterministic
ownership model, structured-concurrency runtime, MIR and direct-native
backends, package tooling, language server, VS Code extension, and maintained
Learn and Manual tracks. It is intended for evaluation and controlled
experiments, not production deployment or execution of untrusted code. It was
developed under the working name Aurora before its first publication.

### Ownership surface

- Bare parameters and receivers grant logical shared access for every type,
  including copy types. `mut` grants exclusive mutable access and `own`
  transfers ownership.
- Bare `match` is shared matching. `match mut value` enables mutable matching
  with writeback, and `match own value` consumes the scrutinee and owned
  payloads.
- Return annotations carry types only. Every return is an ordinary owned
  return.
- `str.len()`, `str.byte_len()`, `list.len()`, `dict.len()`, and
  `set.len()` return `int64`. `str.byte_len()` is the UTF-8 byte count;
  `str.len()` is the Unicode-scalar count.
- The maintained builtin surface now reserves `len`, `str`, `select`,
  `SelectOutcome`, and the `control` module namespace. Rename conflicting user
  declarations.
- Lightweight tasks run on pinned cooperative OS workers. Per-producer Queue
  order stays FIFO, but global sibling
  scheduling and output order are unspecified. Programs must synchronize any
  order they observe.
- The native artifact-cache format is `aura-native-cache-v5`.

### Language

- Added fixed structural tuples, recursive unpacking and patterns, recursive
  equality, and whole-source copy/move behavior.
- Added conditional expressions, `in`/`not in`, chained comparisons,
  `enumerate` and `zip` loop forms, and maintained `len` and `str` builtins.
- Added eager owned list, set, and dictionary comprehensions, including nested `for`
  clauses and left-to-right filters. Generator expressions remain rejected
  with guidance to use a comprehension or explicit loop.
- Added owned `list[T]` and Unicode-scalar `str` slicing with omitted
  endpoints and one-time negative normalization. Aura traps invalid or
  reversed ranges with `AU4003`; slice bounds are not clamped. Steps, slice
  assignment, str integer indexing, and views
  remain unavailable.
- Added checked contextual narrow integers, wrapping and saturating integer
  methods, multiline delimiter continuation, assertions, bytes/codecs,
  deterministic seeded randomness, JSON, and the maintained typed
  control-plane modules.
- Kept the Manual reference-frozen: every accepted semantic addition has an
  ADR, executable conformance coverage, examples or tutorials where relevant,
  and MIR/direct parity evidence.

### Runtime and structured concurrency

- Fixed a queue-iteration livelock under oversubscription. Receive iteration
  now subscribes only to producers that are still running; a producer that
  has already completed can no longer keep every consumer in an immediate
  scheduler-ready loop while CPU burners occupy the worker pool. The reported
  iteration-consumer shape is pinned on MIR and direct at the default worker
  count.
- Replaced the periodic scheduler tick with persistent readiness registration,
  heap deadlines, cross-worker notifications, and loop-backedge fairness
  checks. Idle workers block until runnable work, I/O readiness, or a deadline.
- Added guarded 512 KiB default task stacks and explicit bounded stack-size
  overrides, compiler-derived structural `Transfer`, conditional task-handle
  Copy, and statically single-consumer non-repeatable results.
- Added typed heterogeneous `select(...)` across Queue, Task, and Duration
  sources, plus `wait_any`, `wait_all`, cancellation, scheduler-aware Queue
  operations, and structured child cleanup.
- Added a lazily created blocking-I/O pool. `AURA_BLOCKING_WORKERS` selects an
  exact positive worker count;
  `AURA_BLOCKING_QUEUE_CAPACITY` optionally bounds accepted pending work.
  Invalid settings fail before user code with `AU4006` on both backends.
- Expanded the maintained filesystem, process, TCP/UDP, HTTP, WebSocket, Unix
  socket, TLS, JSON, and control-plane surfaces with typed errors, explicit
  limits, timeout policy, cancellation behavior, and deterministic cleanup.
- Made the direct-native artifact cache content-addressed, integrity checked,
  concurrency safe on maintained Unix hosts, and optional for installed
  immutable runtimes. Long cold operations report whether Aura is waiting for
  a concurrent build or building the native program.

### Callables and closures

- Added structural `def(...) -> ...` types and Copy/Transfer named-function
  values, with inference, generic specialization, cross-module use, and both
  backend implementations.
- Added eager callable-powered natural and keyed `list.sort`, plus `map` and `filter`, and
  let `control.retry` accept repeatable capturing closures as well as named
  functions.
- Added contextually typed expression lambdas. Captures are by value: Copy
  values are snapshotted, non-Copy values move at creation, read-only closures
  are repeatable, and a consuming capture makes the closure single-use. A
  closure is Transfer only when each capture is Transfer.
- Callable equality is uniformly rejected for named function values and
  closures. Compare call results or carry an explicit discriminant instead.
- Mutable captured state, capability capture, nested capture of an enclosing
  lambda's bare parameter, and arbitrary persistence of capturing-closure
  metadata remain outside the 0.2 surface. ADR-0038 defines the planned 0.3
  loan/view foundation.

### Foreign function interface

- Added explicitly authorized FFI v0 packages and direct synchronous
  `extern "C"` calls to process-global symbols.
- The supported ABI includes fixed-width scalars, pointer-length str and
  byte views, and non-null opaque handles. Package manifests must opt in and
  dependency authorization is reported exactly from the root package.
- FFI declarations are a native trust boundary. False declarations or
  misbehaving C code can violate Aura's invariants; callbacks, variadics,
  raw pointer values, nullable handles, returned views, retained views, and
  dynamic-library selection remain unsupported. The MIR and direct backends
  use the same validated ABI description and host-call engine.

### Numeric arrays

- Added owned contiguous row-major `Array[T]` for `int32`, `int64`, `float32`,
  and `float64`, with shape metadata and rank of at least one.
- Added `zeros`, `full`, and `from_list`; multidimensional get/set; `fill`;
  first-axis owned copying slices; map; sum/min/max/mean; exact-shape
  elementwise arithmetic; and scalar arithmetic.
- Elementwise and reduction work runs in dtype-specialized contiguous native
  runtime kernels. Release disassembly recorded scalar floating-point kernels.
  The Manual records the baseline-host one-million-element measurements and
  their provenance.
- Arrays intentionally have no views, array-shape broadcasting, mixed-dtype
  promotion, equality, shape transformations, autograd, accelerators, or
  integer division. Use explicit casts and owned copies.

### Tooling and diagnostics

- `aura --version` now prints the preview channel and 12-hex-digit source
  commit (`aura 0.2.0-preview (<commit>)`), so preview executables are
  distinguishable from a future final 0.2.0. Release publication is marked as
  a GitHub prerelease and includes a generated, verified `SHA256SUMS` asset.
- AU3002 diagnostics use the concise wording “shared values” and retain the
  explicit stable code.
- Added `aura run --backend auto|mir|direct`, native builds with relocatable
  runtime/link manifests, a content-addressed native cache, function-level
  `aura test` discovery, recursive formatting/testing, package/workspace
  resolution and lockfiles, and compiler inspection/analysis commands.
- Added complete typed Aura call frames and child-task ancestry to MIR and
  direct runtime failures. Human diagnostics, schema-version-1 JSON, analysis,
  the language server, and the VS Code extension preserve the structured
  records. A private direct-runtime trap channel keeps ordinary process exit
  status distinct from `AU####` runtime failures.
- Added stable dedicated codes for semantic defect classes, exact
  UTF-8/source spans, completion recovery on incomplete programs, hover and
  go-to-definition, and maintained example-file regression coverage.
- Release archives carry the compiler, native runtime, and linker manifest.
  Installed archives can check, run, and build Aura without Cargo or a source
  checkout; a host C compiler is still required for native output.

### Current limits

- Aura 0.2.0 is a technical preview whose compatibility may change. Production
  systems, sandboxing, and untrusted-source security are outside this release's
  scope.
- Release archives support glibc Linux x86-64 and macOS x86-64/Apple silicon.
  Windows, musl Linux, other architectures, and cross-compilation are
  experimental source-build territory.
- Structured concurrency is cooperative and pinned. Preemption, migration,
  work stealing, and detached tasks are unavailable; sibling order is
  unspecified, and speedup depends on the workload.
- Owned copies are the only 0.2 slicing model. ADR-0038's place loans, returned
  views, mutable closure capture, and view-aware concurrency checks target 0.3.
- Arrays are CPU-only and intentionally narrower than NumPy; externs are
  direct-call-only values on both maintained backends; imported modules have no
  runtime initialization side effects; package registries and publishing are
  not implemented.
- Resource caps, protocol boundaries, backend-specific FFI availability, and
  failure guidance are normative in the Manual's
  [Current Limits](docs/manual/current-limits.md) and
  [Status And Compatibility](docs/manual/status-and-compatibility.md) pages.

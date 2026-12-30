# Task Board

Last updated: 2026-12-30

## 0.20 Native Performance (in progress)

- Target: speed up ordinary Aura programs from the 0.19 source cutoff.
  Compare the unchanged cross-language suite with both Rust profiles.
- Done: branched from `d99a2145`, fused scalar generator reductions,
  derived checked prefix bounds and profiled the slow programs. Added a
  single-worker entry for native programs with no task starts and a bulk
  fill for counted scalar lists. Added compact enum payloads, short
  key lookups, match offsets, branchless index hints and borrowed
  formatted integers. Corrected nested fills and checked LZW output.
  Repeated numeric steps check storage once and keep elements in registers.
  Square grid loops use runtime guards and symbolic bounds for each cell.
  Equal nodes built from frozen recursive variants can share storage.
  Calendar parsing checks fixed fields in pairs. Repeated read-only
  visits to scalar rows can share a table of addresses and lengths.
  Small dictionaries can lend a matching entry without allocating.
  Appending decoded bytes can avoid an intermediate string box.
  Short rows of variants keep their handles in the list value. Contract
  checks end their element loans before a result moves. Read-only
  string copies can cross branches as views. Saved int64 slices can
  use two bytes per element after an exact range check. Private int64
  stacks can keep the buffer and length in registers. Methods that
  append split parts can copy them directly into a string list.
  Repeated variants with one short text field can share frozen values.
  Bounded modular reductions can group eight inputs. Repeated floor
  remainders can share a result across a checked shift. An unobserved
  local list of strings can build the result of a single literal join
  directly. A size error still occurs at the join. Regex match offsets,
  counts and splits can scan simple character runs on ASCII text.
  Captures and replacement can follow runs with literal separators.
  The runtime groups allocations of short rows after seeing one stored.
  A private split at a literal can return two handles directly.
  Native integer dictionaries store pairs of words. Consecutive keys
  can use direct indexing until a gap or reinsertion. Sparse integer
  lookups recheck the full key of a candidate slot. Case conversion
  can read a view or edit the last private copy in place. Private
  byte lists can lend UTF-8 slices for read-only string operations.
  Private rows of plain records can share two buffers. The graph
  benchmark uses 12 runtime boxes for 200,000 nodes. A pure loop
  grouping contiguous record fields can count and scatter in two passes.
  Immediate writes of short integer f-strings use the caller’s frame.
  Private fixed-length int64 lists can use the caller's frame.
  An append can keep its field in place across an empty variant release.
  Independent method receivers can borrow collection fields. Short
  key lookups, membership tests and frozen text can skip runtime calls
  for locking. F-strings can use stable local text and borrowed bytes.
  A private copy of sorted records can keep the stable permutation
  and read each record by position. Small keys and positions can
  share one sortable word when the full ordering fits. Comparing
  adjacent string elements can read their bytes directly. Repeated
  constant reads from one split can share a scan of its prefix.
  A split inside a field can borrow the original text through
  the last read. Stores into string lists and dictionary key updates
  can pass bytes directly. A compact JSON dump can reuse the parsed
  input when its exact spelling matches. Growing buffers reuse free
  larger blocks from the current thread and from other threads.
  A dictionary can keep a string key and an int64 counter in one
  32-byte bucket on x86-64 and lend the counter to the update. A chain of
  literal replacements can compose a byte table and allocate once.
  Private joins can append through recursive helper calls. A run of
  string keys with consecutive decimal suffixes can share a prefix.
  A literal counter increment and its matching insert can share one
  hash table search. Private row walks retain the two buffer addresses
  until the next append, grouped scatter or reinitialization.
  F-strings with several integers and a text temporary can share
  a formatting buffer with an immediate write. Recursive calls can
  resolve a terminal enum case with a guarded integer read.
  Length-only reads of regex split pieces can use Unicode scalar
  counts. Mixed f-strings can share several text temporaries.
  Contract failures can defer their frame until message creation.
  Consecutive guarded list comparisons can carry the value of a
  selected index into the second comparison. A swap and matching
  cursor update can keep the stored value across iterations.
  Small arithmetic functions with contracts can inline across units.
  Short timestamp layouts write digit pairs into inline text.
  Simple failed contracts can enter the pending caller records.
  Short text counters handle hint collisions in the inline lookup.
  A failed int64 contract can format its operands at the reporting site.
  Short decimal views write digits into the caller’s buffer.
  Unlinked fields can reuse short text and scalar list storage.
  Small decimal helpers can write directly to their caller. A private
  list built for a join can start with literal strings. Formatted
  rows can supply the builder without a separate box.
  A bounded modular score and its running total can share a
  group of eight input loads. Sums and differences of two duration
  constructors keep both counts and box the final result once.
  Small text counters pack complete keys of up to seven bytes.
  An eight-entry table can address a key and its value together
  and keep insertion order in eight bytes.
  Proved polynomial sums over a range can use a formula, including
  sums that select or skip a remainder. A helper's precondition
  can guard the full range before a sum uses that helper's body.
  Concatenating several strings keeps short results in the box.
  Counter helpers can borrow cloned keys and consume concatenations
  in a caller buffer, transferring a box for longer strings.
  [Work note](2026-12-30-native-performance.md)
- Verification: the generator matches the loop without per-item boxes or
  clones. All 44 operation probes agree with checked Rust. The example
  walk passed with the hosted budget. All 3,432 compiler tests passed
  on the build with modular prefix totals. All 32 representation tests
  at that point passed. Clippy passed with
  warnings denied on both libraries. At `63697e8d` all 34 outputs
  matched. Eleven runs gave a median 0.881 times checked Rust and
  0.921 times release Rust, with 22 wins each. SQL had the highest
  ratio at 1.867 times release Rust. Excluding the five loopback
  programs gave medians of 0.882 and 0.907 respectively.
  Further tests matched 19 row growth cases and four index diagnostics.
  Graph paths took 210 ms against 227 ms in 21 rotations.
  Streaming 30,000 lines used 30,251 boxes against 60,251.
  The interpreter took 281 ms against 321 ms in 21 rotations.
  All nine extra lookup cases and 432 split results matched MIR.
  All 137 focused compiler tests passed. The 25 diagnostic fixtures
  for assertions, contracts and deferred frames matched byte for byte.
  Regex scanning took 378 ms
  against 401 ms and CSV aggregation took 99 ms against 106 ms.
  All 150 focused tests passed. A* won 54 of 75 paired runs.
  The guarded comparisons matched 5,760 results and five errors.
  The arithmetic inliner passed 151 focused tests and all 25 failure
  diagnostics. The runtime suite passed 2,022 tests.
  All 14 time tests passed. The date benchmark won 27 of 33 pairs.
  Caller records passed 153 focused compiler tests and 26 exact
  diagnostic comparisons. Five focused dictionary tests passed.
  Integer comparisons passed 154 focused tests and all 27 diagnostic
  cases. Six more cases matched MIR, including overflow and recovery.
  All 20,006 decimal spellings and guard bytes matched.
  All 2,029 runtime tests passed. SQL reused 20,021 of 20,022
  short text buffers and won 63 of 101 pairs in a repeat run.
  The focused compiler suite passed 158 tests and the runtime
  passed 2,030. CSV used 46% less peak memory and took 33% less
  time over 51 pairs against the build before the formatting work.
  Moving cursors matched 5,000 output checks and three errors.
  A* took 0.898 times its previous wall time over 77 pairs.
  Modular totals matched 4,128 results and five overflow errors.
  Hashing took 0.898 times its previous wall time over 89 pairs.
  All 161 focused compiler tests passed.
  Duration arithmetic matched 3,042 results and three error cases.
  Date and time took 0.850 times its previous wall time over 53 pairs.
  All 163 focused compiler tests and 2,032 runtime tests passed.
  The interpreter took 0.923 times its previous time over 55 pairs.
  Out-of-order numbered counter keys cut cache CPU time to 0.782
  over 103 pairs. All 2,036 runtime tests passed. Kept signed-limit
  lookup tests and dropped the inconclusive change to return values.
  Appending a field and joining text passed 166 focused tests. Record
  sorting took 0.953 times its previous time over 71 pairs. Generators
  with scalar helpers proved all 16 fixture checks, passed 14 focused
  tests and took 0.909 times a hand-written loop in a preliminary run.
  Direct sums matched 1,002 reference answers. The filtered generator
  took 1.015 times its corresponding loop over 49 rotations.
  Sums through helpers proved 160 checks and matched 1,002 results.
  They took 1.012 times their corresponding loop over 67 rotations.
  The smaller table passed 94 focused tests. The interpreter won 67
  of 99 pairs at 0.968 times the prior wall time.
  All 171 focused compiler tests passed. Word frequency avoided
  458,333 backing buffers with inconclusive timing in 69 pairs.
  At `bb785c13` the 34 medians gave ratios of 0.927 to checked Rust
  and 0.971 to release Rust. All outputs matched with 18 and 17 wins.
  Excluding loopback programs gave 0.933 and 0.934. Variation across
  samples still permits parity. With counter arguments passed as views,
  word frequency used 958,333 fewer boxes and took 0.885 times
  its previous wall time over 67 pairs.
  All 2,040 runtime tests and 173 focused compiler tests passed.
  Borrowing string parts across integer methods saved three boxes
  per log line. Regex scanning took 0.928 times its previous
  wall time over 57 pairs.
  List copies with optional edits passed 174 focused tests and
  matched an independent reference on 2,290 words. Word frequency
  saved another 347,943 boxes with inconclusive timing.
  Immediate copies with borrowed string indices passed 176 focused
  tests, 234 lookups and five misses. Rendering 100 pages saved
  2,400 boxes and clones. Timing was inconclusive.
  Packed integer pairs passed 101 focused runtime tests and
  agreed on 3,910,960 lookups per native mode. Compression took
  0.885 times its previous wall time over 93 pairs. The full
  comparison gave 23 wins per Rust profile and medians of 0.895
  checked and 0.883 release. SQL exceeded the ceiling at 2.132.
  Short replacement results use inline storage. All 12 text method
  tests passed. Timing for the two renderers was inconclusive.
  Read-only JSON walks passed 179 focused compiler tests and all
  nine CLI backtrace tests. Both native modes matched 516 documents
  and six errors. JSON round-tripping took 45.67 ms against 121.08
  for checked Rust and 117.61 for release Rust in 25 rotations.
  A string list can decode a slice directly when the error arm
  returns a literal. All 180 focused compiler tests passed. MIR and
  both native modes agreed on 4,282 slices and seven range failures.
  The extra check disappeared from 213,398 SQL appends. The timing
  interval included one.
  At `34d1e21b` all 34 programs agreed across four builds.
  Eleven runs gave medians of 0.824 times checked Rust and 0.831
  times release Rust, with 25 and 24 wins. The browser had the
  highest ratios at 1.928 and 1.899. Removing the five loopback
  programs gave medians of 0.816 and 0.817.
  Regex replacements consumed only for length count characters
  during expansion. All 21 regex runtime tests passed. MIR and both
  native modes agreed on 3,264 lengths. The scan took 0.948 times
  its previous wall time in 47 pairs.
- Remaining: reduce text temporaries and profile slow programs.
  Verify the final build with the full test suite and both
  Rust profiles. Discarded prefetch and zero-fill
  experiments after mixed results. Dropped a change to arithmetic after
  indexing when four of six programs slowed down.

## Remove proved checks by default (in review)

- Target: `aura build` leaves out the checks it proves, the last decision of
  ADR-0220, once the differential tests cover the full corpus.
- Done: ADR-0306, checkpoint 97, `--keep-proved-checks`, bounded solver
  effort, manual, book and changelog.
  [Work note](2026-12-23-remove-proved-checks-by-default.md)
- Remaining: CI and a full comparison run on the branch.

## Verifier false failures (in review)

- Target: correct programs that `aura verify` reported as unproved.
- Done: durations and waits, `control.retry`, `min` and `max`, owned
  patterns, decorated functions, source lines. ADR-0310 and ADR-0311.
  [Work note](2026-12-23-verifier-false-failures.md)
- Remaining: CI on the PR.

## Everyday language features (C14, in review)

- Target: lazy iterators and generator expressions, sortable tuples,
  comparator sort, run-time f-string widths, float division by zero giving
  inf or NaN.
- Done: all five, ADR-0296 to ADR-0299, checkpoint 94, AU2230 to AU2233,
  manual, book and changelog. [Work note](2026-12-18-everyday-language-features.md)

## Proof soundness fixes (in review)

- Target: fix what a soundness review of the verifier and the built-in
  proof engine found.
- Done: erased proofs must end, writes through a view reach their target,
  lock blocks keep class invariants, engine arithmetic near the `i128`
  limits. [Work note](2026-12-18-proof-soundness-fixes.md)
- Remaining: CI on the PR.

## Lint command and REPL (C16, in review)

- Target: `aura lint` with warning rules, settings, suppression and fixes,
  and an interactive `aura repl`.
- Done: ADR-0303, ADR-0304, checkpoint 96, `AU2271` to `AU2280` (`AU2270`/`AU2273` withdrawn for `AU2200`/`AU2201`),
  `AU1230`, `AU1231`, the [Linting](../docs/manual/cli-and-tooling.md#linting)
  and [REPL](../docs/manual/cli-and-tooling.md#repl) sections, book
  appendix D. [Work note](2026-12-18-lint-and-repl.md)
- Remaining: CI on the PR. Lint findings in the language server.

## Standard library contracts (C12, phase 8a, in review)

- Target: every function of the Aura-source standard library proved or
  trusted with a reason, every public one with a contract or a written
  reason, and a CI gate that keeps it so.
- Done: contracts across all 23 source modules and 4 new host contract
  files, `aura verify --std all --strict` (AU5240) and its workflow,
  `@trusted` on impl and property methods (ADR-0290), proved library
  `ensures` not re-checked at run time (ADR-0291), checkpoint 92, three
  library bugs fixed. [Work note](2026-12-18-standard-library-contracts.md)
- Remaining: CI on the PR.

## Derived traits and generic JSON codecs (C15, in review)

- Target: derived `Eq`, `Hash`, `Ord`, `Display`, and `json.Codec` for
  generic types.
- Done: prelude traits, the derive pass, generic codecs through forwarder
  specialization, fixtures, docs. [Work note](2026-12-18-derived-traits.md)
- Remaining: CI on the PR.

## WebAssembly commands and libraries (in review)

- Build a command for Wasmtime and an import-free library for JavaScript.
- [Checkpoint 89](../architecture_docs/89-webassembly-target-design-checkpoint.md),
  [manual](../docs/manual/webassembly.md) and
  [examples](../examples/webassembly/) cover both targets.
- Both examples verify and run under their hosts. See the
  [work note](2026-12-17-webassembly.md) for checks and limits.

## Task preemption (in review)

- Give tasks a 5 ms slice on both backends. Let idle workers schedule
  preempted tasks and keep workers available during blocking waits.
- [Work note](2026-12-17-task-preemption.md) covers scheduling, foreign
  calls, backend tests and documentation.
- Integration checks and benchmark results are pending.

## Compiler diagnostics (in review)

- Collect independent errors, warn about unused code, and offer fixes in
  the CLI and language server.
- [Design](../architecture_docs/85-multi-error-diagnostics-design-checkpoint.md)
  and [verification notes](2026-12-17-diagnostics.md).
- Remaining checks include the hosted Linux, macOS and Windows suites.
## Verifier coverage

- Target: shared payload invariants, float ranges and tensor metadata.
- Scope and proof boundaries are in [checkpoint 86](../architecture_docs/86-verifier-coverage-phase6-design-checkpoint.md).
- Completed the three models and their negative tests. The differential
  sample passed all 29 programs. [Verification results](2026-12-17-verifier-coverage.md)

## HTTP/2 (in review)

- Direct clients negotiate HTTP/2 and share connections across tasks.
- The listener accepts cleartext HTTP/2 and streams HTTP/1.1 and HTTP/2 responses.
- The combined example and platform checks passed. See the
  [work note](2026-12-17-http2.md) for verification and limits.

## Proved-check removal fixes (in review)

- Target: fix the three findings of the proved-check differential tests.
- Done: dict walks need an in-order index, owned-match tag rechecks stay.
  [Work note](2026-12-15-proved-check-removal-fixes.md)
- Remaining: CI on the PR.

## Proof steps and the stability report (C9, in review)

- Target: phase 7 of the proof-driven plan: `calc`, `by`, triggers,
  `reveal` for opaque specs, recursive specs past the unfolding limit, and
  the proof stability report.
- Done: ADR-0241 to ADR-0244, checkpoints 76 and 77, AU5165, the
  [Proof Steps](../docs/manual/contracts.md#proof-steps) and
  [Proof Stability](../docs/manual/verification.md#proof-stability)
  sections, a book section in chapter 11.6.
  [Work note](2026-12-13-proof-steps.md)

## Core library contracts (C10, in review)

- Target: contracts for `io`, `time`, `sync`, `random.Rng`, the prelude, and
  the `Array` and `tensor` members the verifier did not follow.
- Done: ADR-0202, checkpoint 44, `time` host contracts and `DateTime`
  invariants, `Rng` members, `sync.Map.len`, tensor and Array member
  shapes. [Work note](2026-12-13-core-library-contracts.md)
- Remaining: CI on the PR.

## Verifier coverage leftovers (C7, in review)

- Target: `aura verify` models `sum`, running totals, dict values that are
  objects or lists, `Result` payload contracts, local function contracts,
  closures passed as contracted callables, and generator `ensures`.
- Done: ADR-0235, ADR-0236, manual and book updates, tests.
  [Work note](2026-12-13-verifier-coverage-leftovers.md)
- Remaining: CI on the PR. Nested comprehensions stay not modeled.

## Bundled Z3 (complete)

- CLI archives carry the pinned solver on all five platforms.
- The Linux x86-64 archive proof passes without a host solver. The release
  matrix checks each native archive.
  [Packaging](2026-12-13-bundled-z3.md) · [Verification](2026-12-15-bundled-z3.md)

## Proved Check Differential Tests

- Completed the comparison of checked native, check removal and MIR runs.
  All 22 Linux sample cases pass with 102 checks removed.
- Review the weekly reports and the three named compiler findings.
  See the [work note](2026-12-15-proved-check-diff.md).

## Data Format Contracts

- Added CSV and HTTP source contracts and host clauses for HTTP, regex
  and TOML. [Work note](2026-12-13-format-contracts.md)
- Follow up on JSON name resolution, XML type imports, YAML result
  predicates and the public regex methods.
  See [checkpoint 84](../architecture_docs/84-http-csv-checkpoint.md#data-format-contracts).
## Crypto module

- Added byte-list cryptography, host contracts, published vectors and a
  runnable example. [Work note](2026-12-13-crypto.md)
- The dependency audit and published vectors passed. Hosted CI is pending.

## Archive path validation (in review)

- Zip and tar resolve destinations and link targets during extraction.
  The defaults and resource limits stay unchanged.
- The runtime, compiler, documentation, audit and native binary checks passed.
  See the PR for the platform results.
  [Work note](2026-12-13-archive-path-validation.md)

## Watcher Overflow (in review)

- `fs.watch` accepts a queue capacity and reports lost events before
  retained changes. Both read methods let consumers rescan and continue.
- The queue, runtime, compiler, audit and native binary checks passed.
  [Work note](2026-12-13-watcher-overflow.md)

## File and Data Contracts

- Target: check host boundaries and prove caller claims for fs, sqlite,
  zip, tar, image and tz.
- Added source and host clauses, caller and runtime tests, and the
  [image example](../examples/io/image_contracts.au).
- [Verification and remaining checks](2026-12-13-data-contracts.md)

## Verification in every build (in progress)

- Target: phase 2 core of the proof-driven plan. `aura build`, `run` and
  `test` verify first; `[verify] level`; `--no-verify`; bundled solver
  lookup; engine-only fallback. Gates 0.19.
- Done: ADR-0224, ADR-0225, gate, levels, docs, repository sweep.
  [Work note](2026-12-05-verification-in-every-build.md)
- Remaining: CI on the PR.

## Editor proof status

- Target and scope: show proof statuses and actions in the language server and VS Code.
- Done: function lenses, file summary and proof quick fixes.
- Verification and follow-up: [work note](2026-12-13-editor-proof-status.md).
## Zstandard compression

- The `zstd` module and `.tar.zst` share a bounded decoder. Checkpoint 41
  and ADR-0197 record the limits and stream behavior.
- [Work note](2026-12-13-zstd.md) tracks tests, binary size and CI.

## Library contracts (C2)

- Target: library calls get contracts the verifier assumes and the runtime
  checks; contracts for the pure-Aura std modules.
- Done: ADR-0238, ADR-0239, checkpoint 74, `aura verify --std`, the
  [Library Contracts](../docs/manual/library-contracts.md) page.
  [Work note](2026-12-05-library-contracts.md)
- Follow-up: wave 2 contracts for host modules (Codex, Gemini); clauses that
  call non-spec methods.

## Generated Contract Tests

- Target: exercise contracted functions with generated inputs.
- Scope: input search, MIR calls, reports, CLI tests and documentation.
- [Work note](2026-12-13-contract-tests.md)

## Spec quality: lints, examples, `aura spec` (in review)

- Target: phase 4 of the proof-driven plan, minus mutation testing
  (checkpoint 78) and `aura test --contracts`.
- Done: spec lints AU5170 to AU5173 with `@allow`, `example` clauses checked
  by the verifier (AU5174) and run by `aura test`, `aura spec`.
  Checkpoint 72, ADR-0231 to ADR-0233.
  [Work note](2026-12-05-spec-quality.md)
- Mutation scores: examples 68.09%, fixtures 52.85%, stdlib none yet (no
  contracts). [Scores](2026-12-05-mutation-scores.md)
- Follow-up: the build reads the level from `Aura.toml`.

## Proof-driven charter (complete)

- Target: phase 0 of the proof-driven plan John accepted on 2026-12-02.
- Done: checkpoint 70, ADR-0220, positioning, README and `AGENTS.md`.
  [Work note](2026-12-02-proof-driven-charter.md)
- Follow-up: phases 1 and 3 in their own threads.

## Native Benchmarks

The benchmark runner discovers package source functions and measures them
in native release builds. The report supports saved baselines and regression
thresholds. [Work note](2026-12-02-native-benchmarks.md)

## HTTP Client Extras

- Target: HTTP and HTTPS proxies, an opt-in cookie jar, repeated response
  headers, and streamed request bodies.
- Scope and verification are in the [work note](2026-12-02-http-client-extras.md).

## Data Formats

The import follow-up publishes `yaml`, `xml`, and typed `toml` for the
interpreter and LLVM backend. [Work note](2026-12-03-data-format-imports.md)

<!-- Historical staging checkpoint.
The tools and formats integration branch includes staged YAML, XML and typed
TOML runtime codecs. Publishing them requires native host entries from the
compiler and runtime workstream. XML also needs an owned reader handle.
[Design and verification](2026-12-02-data-formats.md)
-->

## CSV Records

- Scope: UTF-8 reader and writer, custom quoting and delimiters, and streaming
  header-based dictionary rows over `fs.File`.
- The CSV smoke test passes on the MIR and native backends on Linux.
  Hosted checks are pending.
- [Work note](2026-12-02-csv-records.md)

## Release 0.18.0-preview (complete)

- Target: John's 2026-11-29 request to release what has landed on
  `main`. Details are in `2026-11-29-v0.18.0-preview-release.md`.
- Done: PR #349 merged as `c97052ba`, tag `v0.18.0-preview` pushed on
  2026-11-29, Release run `46297879184` green, archives, target packs and
  extension 0.18.0 published. The packages are built and attached; their
  publish pushes wait on secrets.

## Aura As A C Library (in progress)

- Target: John's 2026-12-02 approval ("Start those 3") of hosted builds
  that export `export "C"` functions as a C library for C and Python.
  Details are in `2026-12-02-c-libraries.md`, ADR-0205 and checkpoint 62.
- Done: `aura build --lib` for shared and static libraries on Linux, macOS
  and Windows, the generated header, text across the boundary, calls from
  any thread on the library's own workers, `<name>_last_error()`, and
  `examples/c_library` with C and Python callers.
- Follow-up: lists and records across the boundary, `--target` and
  `--debug` for libraries, generated Python bindings.

## Rust speed (in progress)

- Target: John's 2026-11-24 goal that Aura programs run as fast as their
  Rust versions in `benchmarks/cross_language/`. Rounds 1 and 2 are in
  `2026-11-24-rust-speed-round-1.md`, rounds 3 to 16 in
  `2026-11-26-rust-speed-rounds-3-16.md`.
- Done: `Result` values and local `str` values travel as words, copy
  elements and fields are lent in place, and slow paths leave hot loops.
  The median program runs 1.80 times Rust's instructions (2.41 after
  round 3); only `lzw_compress` (3.03) and `mini_browser` (3.31) are
  above 2.5.
- Follow-up: `mini_browser` waits on the text thread's stable `str` view
  (after #328); `lzw_compress` result boxing; `sql_engine` conditions;
  `order_book` layout rechecks on `self`.

## Compile-Time Evaluation And Conditional Compilation

Module constants can evaluate through MIR at build time. Conditional suites select imports, declarations and statements by target, build profile and package features. The 0.18 integration work includes the command line, editor and a freestanding kernel example. [Work note](2026-11-24-compile-time.md)

## Freestanding machine code

The three freestanding targets support typed assembly, interrupt entries
and privileged operations. The x86-64 kernel board checks two interrupt
returns in QEMU. [Design and local results](2026-11-24-freestanding-machine-code.md)

## Aura test coverage

- Target: report lines and branch outcomes for the package's own modules
  as a summary, an HTML page, and optional LCOV output.
- Implementation: the opt-in pass counts interpreted code using the
  compiler's existing source locations. The CLI example runs in the
  coverage command tests.
- Verified locally: all three coverage command tests, formatting, audits,
  documentation examples, and the binary-size script tests pass.
- Follow-up: native coverage needs a separate test entry point and counter
  transport. Verification and ownership boundaries are recorded in the
  [work note](2026-12-02-test-coverage.md).

## Release 0.18 systems data

The integration branch adds writable freestanding module cells, inline arrays, typed pointers, C layout controls, wide integers and ordered subword atomics. [Implementation and validation](2026-11-24-systems-data.md)

## Class items for 0.18

Field delegation, property setters, destructor hooks and method decorators passed 62 combined interpreter and native output comparisons. All three measured programs met the instruction-count gate. [Verification results](2026-11-24-class-items.md) and [integration pull request](https://github.com/johnolafenwa/Aura/pull/317).

## Freestanding heap

- Target: memory at run time in freestanding builds (ADR-0128), and after
  it the heap values of the language there. Scope: the `mem` module, the
  freestanding emitter, and a new Aura source file. No file of the runtime
  moves.
- Done: the allocation hooks `aura_alloc`, `aura_free`, and `aura_realloc`;
  `mem.alloc`, `mem.free`, `mem.realloc`, `mem.heap_add_region`, and
  `mem.heap_free_bytes` in hosted and freestanding builds; the default
  allocator in `crates/aura-compiler/std/freestanding_heap.au`; the heap in
  the example kernel.
- Verified locally on Linux x86-64: 9 compiler tests, 5 command tests, and
  4 runtime tests for the heap pass. The example kernel boots under QEMU on
  RISC-V and AArch64 and prints `h=76127` and `f=0`.
- Done after that, not yet in a pull request: tuples, enums, and `Result`
  of words in freestanding builds, kept in machine words (ADR-0129), with
  `try` on them, and enums that hold themselves in counted heap blocks
  (ADR-0160), `str` with its first operations and f-strings, and lists of numbers,
  text, classes, enums, and lists, 22 compiler tests and 6 command tests.
  [Notes](2026-11-24-freestanding-values.md)
- Remaining: `dict`, `set`,
  and closures in freestanding builds, by route D1 of
  [checkpoint 40](../architecture_docs/40-freestanding-heap-design-checkpoint.md),
  a lean value layer written in Aura, which the owner chose.
  [Notes](2026-11-24-freestanding-heap.md)

## Dict and set speed (in progress)

- Target: John's 2026-11-24 goal of Rust's speed, dict and set half.
  Details and measurements are in `2026-11-24-dict-and-set-speed.md`.
- Done: one-call hashing, single-probe `int64` inserts, removes that build
  no `Lookup`, and loops over `items()`, `keys()` and `values()` that walk
  the dict and make no list. `dict_remove` went from 9.9 to 2.6 times
  Rust's instructions and one entry of an `items()` loop from 4,046
  instructions to 252.
- Done: a `str` key read from a list is looked
  up where the list holds it (`keys[i] in table` 4.2 to 1.4 times Rust).
- Done: fused `int64` lookups and inserts (SipHash kept, John's choice),
  and `str` keys in small dicts compared in place (`interpreter` 3.6%
  fewer instructions).
- Next: one probe and no copy for the counting idiom on a viewed key.

## Verification in the documentation (complete)

- Target: John's 2026-11-24 request that `aura verify` be prominent across
  the documentation and the book. Details are in
  `2026-11-24-verification-in-docs.md`.
- Done: the README, the site landing page, the install guides, the Manual
  and chapters 1 to 21 of the book present contracts and proofs, and
  `docs/manual/verification.md` lists what the verifier does not model.
- Follow-up: update that list and the book passages that state a limit as
  each verifier gap closes.

## Release 0.17.0-preview (complete)

- Target: John's 2026-11-23 choice to land the work that Codex left and
  prepare the 0.17.0 preview. Details are in
  `2026-11-24-v0.17.0-preview-release.md`.
- Done: PR #311 merged as `6642a7c2`, tag `v0.17.0-preview` pushed on
  2026-11-24, Release run `45367623676` green, five archives, four target
  packs and extension 0.17.0 published. The packages are built and
  attached but not published.
- Follow-up: find why the command integration tests can hang on Windows
  after they pass, find what `raytracer` and `order_book` run more of,
  keep the set union test out of the plain dictionary lookup, and renew
  the extension publishing token before 2026-12-01.

## Verification gaps (in progress)

- Target: John's 2026-11-24 request to close the gaps a survey of
  `aura verify` found on 0.17.0. Notes are in
  `2026-11-24-verification-gaps.md`.
- Stage 1, wrong answers: a check that reads an unmodeled result is
  reported as not modeled instead of failed, a contract that can never
  hold is `AU5120`, `Span`, view and `Array` indexes are checked,
  generator bodies assume their `requires`, trait implementation methods
  assume class invariants, and a call keeps the fields its callee cannot
  write.
- Stage 1 merged in #321.
- Stage 2, coverage: lists (membership, slices, sort, comprehension
  lengths, min/max, lists of lists), integer bit operations, shifts and
  `math`, `str` methods and f-strings, closures called where they are made,
  class invariants inside other values, `match` expressions, union calls,
  package mode with `--deny` and `--must-verify` (`AU5122`),
  `aura test --verify`, and module-level code.
- Stage 3: `control.recover` of named functions, values inside a held
  lock, tensor shapes, a two-step solver retry (undecided checks on the
  run-pass fixtures 51 to 18), a solver watchdog, and
  `aura verify --cross-check` with `AU5123`.
- Left: contracts on local `def` functions and an in-source must-verify
  marker (parser changes), `match` and `is_ok()` in contracts (sema),
  element facts of comprehensions and `sum`, dict values of class type.

## Combined feature verification

The Linux x86-64 package for `1a5c2eb0` passed 1,123 documentation examples
and 162 language-server tests. The same source passed 2,212 compiler and
1,474 runtime unit tests. Both Linux packages reproduced the final queued
value after the producer exited and closed every entered scope before a
stack-exhaustion diagnostic. [Combined checks and package results](https://github.com/johnolafenwa/Aura/pull/309)

In the eight native benchmark suites, 38 of 40 workloads on this package
ran faster than Python and within three times Rust. The C text callback took
58.29 ns in Aura, 19.16 ns in Rust and 534.70 ns in Python. JPEG decoding
took 10.2 ms in Aura, 9.7 ms in Rust and 9.5 ms in Pillow. The earlier
hosted run met both targets on 39 of 40 and finished ahead of Python on all
40. [Hosted benchmark run](https://github.com/johnolafenwa/Aura/actions/runs/44225018396)

At `344b3b09`, all 2,213 compiler and 1,488 runtime unit tests passed
locally. The hosted runs covered 97.48% of functions and 96.53% of lines
on Ubuntu, and 97.46% of functions and 96.51% of lines on Apple Silicon.
Linux ARM64 passed all 1,137 fixtures under both the interpreter and native
backend. [Linux coverage](https://github.com/johnolafenwa/Aura/actions/runs/44276369421/job/134705451158) · [Apple Silicon coverage](https://github.com/johnolafenwa/Aura/actions/runs/44276369421/job/134705450675) · [ARM64 parity](https://github.com/johnolafenwa/Aura/actions/runs/44276369421/job/134705451098)

The Linux x86-64 package for that revision beat Python on 38 of the same
40 workloads and took at most three times Rust on 39. It met both targets
on 37 in the initial measurements. The C text callback took 66.16 ns in
Aura, 20.25 ns in Rust and 582.37 ns in Python. JPEG decode took 8.7 ms,
9.1 ms and 8.4 ms respectively. UTF-16 round-trip was the other miss in
the initial five trials. A separate 15-trial repeat took 5.83 ms, 5.90 ms
and 8.27 ms with the same checksum. [All measurements](https://github.com/johnolafenwa/Aura/pull/309)

## Failure recovery

- Both backends implement `control.recover` and stack-bounded recursion.
  Five fixtures cover task cancellation, cleanup, ownership and diagnostics.
  Runtime tests also check portable native recovery, argument ownership,
  nested cancellation and cleanup when its execution stack is abandoned.
- A release build measured 1.35 ns per successful scalar call and 104.49 ns
  per caught literal assertion. With an interpolated message the medians
  were 5.53 ns and 781.29 ns. Both variants beat Python and came within
  twice Rust’s success time.
- The [work note](2026-11-17-failure-recovery.md) records the verification
  and example. [PR #302](https://github.com/johnolafenwa/Aura/pull/302)
  targets the shared integration branch.
- Both backends preserve C cleanup and the recovered diagnostic when a C
  text callback traps or recovers an inner failure.

## Shared Mutable State (implemented)

- The sync module provides `Mutex[T]`, `AtomicInt`, `AtomicBool` and
  `Map[K, V]`. Checkpoint 31 and ADR-0102 cover the design.
- Empty collection literals in generic class initializers keep their
  specialized element type. The compiler regression covers both a local
  class and an imported mutex. See `2026-11-17-shared-state.md`.
- ADR-0103, the manual and Chapter 15 describe shared state. Runtime,
  verifier, CLI and editor regressions cover lock release, handle transfer
  and the multi-task example.
- The integrated compiler at `92535bb9` finished ahead of Python and within
  three times Rust on all six shared-state workloads. The uncontended lock
  took 19.5 ns per update. The four-task mutex took 411 ms in Aura, 307 ms
  in Rust and 546 ms in Python. Five alternating same-runner trials put
  the earlier and current Aura mutex medians at 780 and 343 ms.
  [Shared-state measurements](../benchmarks/shared_state/README.md)

- The combined mutex and recovery fixture holds one lock in the caller,
  recovers a failed call holding another, and checks that both can be used
  again. See the shared-state work note.

## First-class closures (implemented)

- Target: John's 2026-11-16 approval of item 3 of the missing features
  list: a capturing closure needed an alias and a constructor call to be
  stored, and a lambda is one expression. The design is in
  `architecture_docs/30-first-class-closures-design-checkpoint.md`.
  Details are in `2026-11-16-first-class-closures.md`.
- Done: step 1, ADR-0115. A callable value packs where a `Callable[...]`
  type is expected, and a lambda captures a Copy parameter by value.
- Verification: the compiler unit tests, the fixture suite and the callable
  integration suites on Linux, on both back ends.
- Done: direct calls through stored closures. A closure in a field or a
  list element is called where it is kept, and `benchmarks/closures`
  compares the calls with Rust and Python.
- A confined list caches stored callable addresses. Boxed closures own
  string, nested callable and wide captures independently of their creating
  task. The complete tool runner and decorated functions free every box.
- Calls through `self.steps[index]` and tuple positions pass MIR validation.
  The six release workloads took 0.15 to 2.74 times the Rust wall time.
  Measurements and checksums are in `benchmarks/closures/README.md`.
- Local functions support statement bodies and shared recursion under
  ADR-0116. See `2026-11-17-local-functions.md` for verification.
  With the same runtime inputs, the named local function and typed lambda
  took 386 and 388 ms for 48 million calls, against 296 ms for Rust and
  18,443 ms for Python.


## Ordered collections (implemented)

Five fixtures pass on MIR and the direct backend, including custom ordering,
snapshot independence, B-tree splits and merges, and moving stored values
that cannot be cloned. Editor completions and the manual examples pass.
On the dedicated Linux runner all four int64 workloads beat Python. Aura
took 2.80 times Rust for deque, 1.03 for heap, 2.02 for sorted map and
1.87 for sorted set. Empty and drained collections produced matching
diagnostics on both backends. All 14 required checks passed on the scoped
revision `37062702`, including the full ARM64 backend comparison and
both coverage gates. [Hosted checks](https://github.com/johnolafenwa/Aura/pull/308/checks)
See `2026-11-17-ordered-collections.md`.

## Collections, text, and numbers (three steps implemented)

- Target: John's 2026-11-16 go-ahead for item 6 of the missing-features
  survey. The plan is
  `architecture_docs/32-collections-text-numbers-design-checkpoint.md`,
  and step 1 is in `2026-11-16-collections-text-numbers-step-1.md`.
- Done: 27 `math` functions and `tau`, byte strings, `text[index]`,
  `bytes.encode` and `bytes.decode`, and set algebra (ADR-0110 to 0112).
- Verification: runtime and compiler library tests, fixtures recorded on
  both backends, `check_doc_examples.py`, and the extension grammar tests.
- Step 2 adds BigInt, Decimal and Complex (ADR-0113). All six measured
  workloads in the 21-run feature comparison beat Python and took at most
  1.46 times Rust’s time. In the first integrated Linux run, Fibonacci
  took 6.779 ms in Aura and 6.455 ms in Python. The faster four-limb add
  at `1033d521` took 4.841 ms in Aura, 3.890 ms in Rust and 6.452 ms in Python. Tests
  and measurements are in [the numbers work note](2026-11-17-numbers.md).
- Step 3 adds `Deque`, `Heap`, `SortedMap` and `SortedSet` under ADR-0117.
  The [ordered collections work note](2026-11-17-ordered-collections.md)
  records the fixtures, storage and four benchmark workloads.
- The language server suite passes all 158 tests on Linux after updating
  the set completion list and checking its result and argument types.
- Four cross-language workloads cover integer math, ASCII indexing, set
  union and UTF-16. The compiler and runtime use a scalar integer math entry.
- The measured ASCII index and UTF-16 round trip now complete ahead of
  Python and within the Rust target. The benchmark notes give the source
  shape, check totals and measurements. Materialized union took 4.493 ms
  in Aura, 16.457 ms in Rust and 5.699 ms in Python by elapsed time. A
  process CPU run took 5.451 ms in Aura and 5.150 ms in Python. The
  first write to a shared union cost 10.7% on the mutation workload.

## The `image` module (complete)

- Target: John's 2026-11-16 "lets do 1,2,3" on the graphics options, of
  which this is option 2. Details are in `2026-11-16-image-module.md`.
- Done: PNG, JPEG and Netpbm reading and writing, resize, crop, flips,
  channel conversion, `Array` forms for tensors, the Manual page, book
  section 20.6, ADR-0114, an example and a benchmark.
- Verification: runtime and compiler unit tests with fixtures made by
  Pillow, the example under `aura run` and in a built binary, and
  `benchmarks/image_codec` against Rust and Pillow.
  The documentation build and both dependency audits pass with the pinned glob matcher.
- Left out: 16-bit samples, metadata, other formats, drawing.
- JPEG encoding averages colour across 2 by 2 pixel groups. Both backends
  decode a 20,000-pixel row or column within the caller’s pixel limit.
  [Codec measurements](../benchmarks/image_codec/README.md)

## raylib graphics and FFI v2

- Target: John's 2026-11-16 pick of a raylib example package, plus the FFI
  additions that C graphics libraries need: array fields, unions, and
  arrays of structs. The design is in
  `architecture_docs/29-ffi-v2-graphics-design-checkpoint.md`, and the
  note is `2026-11-16-raylib-and-ffi-v2.md`.
- Done: step 1, `examples/packages/raylib` on the FFI of 0.16: a generated
  binding, a brick game, a 3D scene, and a picture program, with
  acceptance tests on both backends and a CI step that installs raylib and
  a virtual display.
- Done: step 2 (ADR-0106): `array[T, N]` fields, `ptr[Name]` for arrays of
  structs, AArch64 struct arguments that overflow the registers, and a fix
  for a struct placed on the stack when only the other kind of register
  had run out. The binding now covers 587 of raylib 6.0's 600 functions.
- Verification: unit tests in the runtime and compiler, and acceptance
  tests against a C fixture library and raylib on both backends on x86-64
  Linux under Xvfb. The hosted AArch64 raylib run passed all 25 FFI cases
  and the interpreter/native fixture comparison. The FFI v2 calling
  convention was also checked against an AArch64 GCC-built C callee under QEMU.
- Done: step 3 (ADR-0107): `extern "C" union`, with an acceptance test
  that runs an SDL event loop on both backends.
- Step 4 (ADR-0108) adds `cstr` parameters to callbacks and a GLFW
  acceptance test. The manual and chapter 18 cover the copying and
  failure rules. Native callback cleanup also covers a trap in a callback.
- The FFI v2 benchmark covers struct arrays, fixed array fields, union
  reads, and UTF-8 callbacks. Native record arrays with a matching C
  layout copy directly into a call buffer. C-filled union lists used only
  for numeric member reads can reuse those bytes. A callback that only reads
  its text inputs can hold the owned strings on its stack. In the dedicated
  run at `92535bb9`, text callbacks took 29.98 ns in Aura, 9.62 ns in Rust
  and 377.61 ns in Python. All four workloads finished ahead of ctypes. The
  expanded 35-case FFI suite passed under Xvfb with real raylib, SDL2,
  GLFW and SQLite.
  [FFI v2 measurements](../benchmarks/ffi_calls/README.md#ffi-v2-results)

## Three compiler defects from the book sections (complete)

- Target: John's 2026-11-16 ask to fix the defects the book work found.
  Details are in `2026-11-16-book-compiler-defects.md`.
- Done: comprehension element loans end inside their iteration, an inline
  number list takes the byte type of a method parameter, and a static
  musl program reads its arguments from its first stack without `/proc`.
- Verification: the three repros on both backends, new unit tests, a
  run-pass fixture, and the cross-target test, which runs the musl program
  in a bare `chroot`.

## Book chapters on tensors and machine learning (complete)

- Target: John's 2026-11-15 ask for "very strong ml and tensor programming
  content" in the book, with GPT-2 inference. Details are in
  `2026-11-15-book-ml-chapters.md`.
- Done: chapters 21 to 26: tensors, learning from data, neural networks, a
  transformer trained from scratch, GPT-2 from the published weights, and
  devices and speed.
- Verification: every listing with output run with the released 0.16.0
  compiler on the CPU device, the tokenizer compared with the reference on
  313 texts, and `check_doc_examples.py`. Nothing was run on a GPU.
- Found and not fixed: nine gaps listed in the note, the largest being the
  speed of plain `aura run` on long host loops and of the CPU device.

## Book sections for the library, shipping, and Windows (complete)

- Target: John's 2026-11-15 ask to add the gaps the documentation audit
  found to the book. Details are in `2026-11-15-book-library-sections.md`.
  The tensor and machine learning chapters are separate work.
- Done: sections 8.6, 8.7, 16.5, 16.6, 17.4, chapter 20 (a tour of the
  standard library), and Appendix F (Windows).
- Verification: every listing shown with output run with the released
  0.16.0 compiler and compared with the page, `check_doc_examples.py`, and
  the `llms.txt` generator.
- Found: three compiler defects listed in the note, fixed on 2026-11-16.

## Documentation audit against 0.16 (complete)

- Target: John's 2026-11-15 ask, after he read "Aura does not run natively
  on Windows" in the book: bring every user-facing text up to date with
  0.16. Details are in `2026-11-15-docs-audit-0.16.md`.
- Done: the Windows and platform pages (#294), then the Manual, the book,
  the README files, the architecture guide index, the extension snippets,
  and the `llms.txt` generator.
- Verification: 204 printed errors and 146 printed outputs in the docs
  compared with the released 0.16.0 compiler, `check_doc_examples.py`, the
  generator tests, and the docs build.
- Left alone: compiler messages that still say "FFI v0", the dated status
  lines of older design checkpoints, and the chapter measurements in the
  book made with 0.11.

## Release 0.16.0-preview (complete)

- Target: John's 2026-11-14 ask for the 0.16.0 preview. Details are in
  `2026-11-15-v0.16.0-preview-release.md`.
- Done: PR #292 merged as `91218b26`, tag `v0.16.0-preview` pushed on
  2026-11-15, Release run `43695720872` green, five archives, four target
  packs and extension 0.16.0 published. The packages are built and
  attached but not published.
- Follow-up: find a host function's entry once per call, keep the tensor
  free code out of programs that use no tensor, and renew the extension
  publishing token before 2026-12-01.

## Homebrew, apt and Chocolatey packages (built, publishing waits on John)

- Target: John's 2026-11-13 ask for Homebrew, Chocolatey and apt-get
  installs. Details are in `2026-11-13-package-managers.md`.
- Done: the formula, the Debian package and signed apt repository, the
  Chocolatey package, the Release workflow jobs, CI install checks for
  all three, the install guide, and `aura upgrade` deferring to the
  package manager.
- Open: John creates the tap repository `johnolafenwa/homebrew-aura` and
  the secrets `HOMEBREW_TAP_TOKEN`, `CHOCOLATEY_API_KEY` and
  `APT_SIGNING_KEY`. On 2026-11-14 John said the 0.16 release skips the packages for
  now, so the install guides say they are not published yet. Reword them
  in the release that first publishes.

## More platforms: Linux on arm64 and native Windows (in progress)

- Target: John's "more platforms" item. Windows has no local machine and
  is tested on the hosted Windows runner only. Details are in
  `2026-11-12-more-platforms.md`.
- Done: Linux on arm64 builds, tests and ships an archive. Native
  Windows (`x86_64-pc-windows-msvc`) builds, runs the runtime tests,
  links native executables with the Microsoft linker, and has a release
  archive script, an archive smoke test and a PowerShell installer.
- Done 2026-11-13: the `aura` command's 474 integration tests pass on
  Windows in the `windows-integration (command)` CI job.
- Done 2026-11-13: the compiler's and runtime's 60 integration suites
  pass on Windows in the `windows-integration (compiler)` CI job. Two
  Windows bugs fixed on the way: an endless wait on a huge timeout, and a
  connect to `localhost` that used its whole deadline on the first address.
- Done: speed measured on Windows and Linux arm64 with the `Platform
  speed` workflow. Linux arm64 tracks x86-64 Linux. Windows compute
  programs are level with Linux against Rust.
- In progress: Windows network programs, 1.2x to 1.6x of Rust. Socket
  waits now start on the reactor's own thread.
- Done: `aura build --target` for x86-64 and arm64 Linux, glibc and
  static musl, from a Linux host (ADR-0101), with the `cross-targets` CI
  job.
- Done: memory routines for musl programs (`aura-mem`): musl builds run
  0.94x to 1.09x the glibc build's time, down from 1.05x to 1.8x.
- Done: target packs (`aura-<tag>-target-<target>.tar.gz`) built and run
  in CI and the release workflow, `install.sh --target`, and a build
  identity check on installed packs.

## Freestanding builds (complete)

- Target: Batch 12 of the roadmap, approved by John on 2026-11-12. Design
  in `architecture_docs/28-freestanding-design-checkpoint.md`. Details are
  in `2026-11-12-freestanding-builds.md`.
- Done (ADR-0094): `aura build --freestanding` and
  `aura check --freestanding`, `export "C" def`, the `aura_trap` hook,
  targets x86-64, AArch64, and RISC-V, `AU2052`, the undefined-symbol
  backstop, the manual page, and `benchmarks/freestanding`.
- Done (ADR-0095): the `mem` module for plain, volatile, and atomic
  access at a raw address, inline in native code, gated by `allow_ffi`.
- Done: `examples/freestanding/kernel` boots under QEMU on RISC-V and
  AArch64 with output, a lock, and a trap report all in Aura, and book
  section 18.2 walks through it.
- Not scheduled: heap values in a freestanding program, an `unsafe`
  syntax, inline assembly, x86-64 without SSE, 32-bit targets.
## Metal device catch-up (in progress)

- Target: the Metal device runs on the GPU every tensor operation the
  CUDA device runs there, and the workload programs are timed on an
  Apple M2 Pro. Scope: `tensor_metal.rs`, `metal_shim.m`, and the Metal
  routing in `tensor_host.rs`. The CUDA device and a kernel language are
  out of scope.
- Done: MPSGraph steps for `tanh`, `sigmoid`, `erf`, slices and their
  reverse, `expand`, `cat`, `index_select`, `index_add`, `argmax`,
  `argmin`, and random tensors; plans with several outputs; variables
  that wait for the next run.
- Verification: the runtime tensor tests pass on Linux and on an Apple
  M2 Pro, where every GPU test runs on the Metal device. The small
  workloads give the CPU device's results on Metal.
- Remaining: time `benchmarks/tensor` on the Mac on mains power and
  record the numbers.

## GPU tensors (in progress)

- Target: tensors on a GPU for real machine learning work, training and
  inference, checked against PyTorch on an NVIDIA A40 and an Apple M2
  Pro: automatic differentiation, transformer and mixture-of-experts
  support, convolution, mixed precision, optimisers, weights on disk.
- Done: the `tensor` module with CPU, Metal, and CUDA devices, operators
  with a number on either side, benchmarks beside PyTorch, indexed
  operations, device random numbers, automatic differentiation,
  variables, safetensors files, and the transformer layers with SGD and
  AdamW. A small transformer trains on the CPU device in the tests.
- Verification: runtime and compiler library tests pass on Linux. The
  new CUDA kernels pass the CPU emulation and are not yet run on the
  A40. The Metal device runs the new operations in host memory.
- Also done: stacked `matmul` in one cuBLAS call, a mixture-of-experts
  layer with top-k picks, and six workload programs beside PyTorch in
  `benchmarks/tensor/workloads.au`.
- Done 2026-11-13: convolution, pooling and batch norm layers
  (ADR-0100), and the `cnn_train` and `gpt_infer` workload rows.
- Done 2026-11-14: one CUDA kernel for a layer norm or a softmax, and
  an early start of a product's operands, `tensor.set_grad_enabled`.
  `gpt_infer` on the A40 went from 338 to 362 ms to 274 to 277 ms
  against PyTorch's 270 to 272.
- Done 2026-11-24: `float16` tensors, attention heads read in place by
  the CUDA products (ADR-0118), and the `gpt2` and `nanogpt` programs
  with real weights and a real text beside PyTorch. See
  `2026-11-24-float16-tensors.md`.
- Remaining: the Mac runs, Metal support for the new operations and for
  `float16`.

## Release 0.15.0-preview (complete)

- Released everything merged since 0.14.0 as a technical preview: the
  rest of trait objects and FFI v1, streaming I/O with the `http`,
  `regex`, `time`, and `gzip` modules, SIMD, Array v2 items 1 to 4, the
  security review fixes, and the regression and call cost work. It also
  fixes a slowdown that #269 introduced in nested loops over lists.
- Against the published 0.14.0 archive the 30 shared programs take 12.3 s
  instead of 12.7 s and run 4.2% fewer instructions. All 34 take 15.6 s
  against Python's 56.1 s.
- Published 2026-11-12 (tag `eb385a0f` on `2213940d`, release run
  `43262158767`). Details are in `2026-11-12-v0.15.0-preview-release.md`.

## Children of one TaskGroup start late on Linux (complete)

- Reported by the Array v2 work: two CPU-bound children of one
  `TaskGroup` took twice as long as one.
- The children did run in parallel. The second one started about a
  millisecond late, because an idle worker's 20 microsecond wait was
  rounded up to a millisecond by `epoll_wait`. For a child of about a
  millisecond that looks like running one after the other.
- The reactor spins through a caller's wait shorter than 500
  microseconds. Details are in `2026-11-12-task-start-delay.md`.
- Open: an older child still waits 250 microseconds before another
  worker may take it, by design. Two children cost about 0.3 to 0.5 ms
  more per round than one.

## Array v2 (complete)

- Target: the four items John approved on 2026-11-11: views and shape
  operations, broadcasting with axis reductions and elementwise math,
  matrix products beyond two dimensions, and zero-copy transport. Tensor
  and device interop is deferred until John decides on it. Details are in
  `2026-11-11-array-v2.md`.
- Done: item 1. Arrays share reference-counted storage and copy on write
  (ADR-0088). An index takes a coordinate or a slice per axis, with
  steps. `reshape`, `flatten`, `transpose`, `permute`, and slice
  assignment work on both backends.
- Done: item 2 (ADR-0089). Arrays of one dtype broadcast. Reductions take
  an axis. `abs`, `minimum`, `maximum`, the `float64` math members,
  `as Array[T]`, `to_float`, the comparison members, and `Array[bool]`
  masks with `choose` work on both backends. Arithmetic reads views in
  place, selection updates run in place, and a temporary lends its
  buffer.
- Done: item 3 (ADR-0090). `matmul` multiplies stacks of matrices over
  leading dimensions that broadcast.
- Done: item 4 (ADR-0091). Compiled code reads and writes `grid[i, j]` in
  place and reads an Array's layout once per loop. An `extern "C"`
  parameter of type `Array[T]` is a pointer to the elements. The `simd`
  lane classes have `load_array` and `store_array`. Tasks share an
  Array's buffer through `clone()`.
- Verification: the runtime and compiler unit tests, the fixtures, the
  FFI acceptance test, and `benchmarks/array_elements` on both backends.
- Remaining: none in scope. Follow-up candidates are in the work note.

## Array v2 (complete)

- Target: the four items John approved on 2026-11-11: views and shape
  operations, broadcasting with axis reductions and elementwise math,
  matrix products beyond two dimensions, and zero-copy transport. Tensor
  and device interop is deferred until John decides on it. Details are in
  `2026-11-11-array-v2.md`.
- Done: item 1. Arrays share reference-counted storage and copy on write
  (ADR-0088). An index takes a coordinate or a slice per axis, with
  steps. `reshape`, `flatten`, `transpose`, `permute`, and slice
  assignment work on both backends.
- Done: item 2 (ADR-0089). Arrays of one dtype broadcast. Reductions take
  an axis. `abs`, `minimum`, `maximum`, the `float64` math members,
  `as Array[T]`, `to_float`, the comparison members, and `Array[bool]`
  masks with `choose` work on both backends. Arithmetic reads views in
  place, selection updates run in place, and a temporary lends its
  buffer.
- Done: item 3 (ADR-0090). `matmul` multiplies stacks of matrices over
  leading dimensions that broadcast.
- Done: item 4 (ADR-0091). Compiled code reads and writes `grid[i, j]` in
  place and reads an Array's layout once per loop. An `extern "C"`
  parameter of type `Array[T]` is a pointer to the elements. The `simd`
  lane classes have `load_array` and `store_array`. Tasks share an
  Array's buffer through `clone()`.
- Verification: the runtime and compiler unit tests, the fixtures, the
  FFI acceptance test, and `benchmarks/array_elements` on both backends.
- Remaining: none in scope. Follow-up candidates are in the work note.

## SIMD (complete)

- Target: the four pieces John asked for on 2026-11-11: wider Array
  kernels, more vectorized Array kernels, vectorizable user loops, and
  explicit vector types. Details are in `2026-11-11-simd.md`.
- Done: AVX2 copies of the Array kernels chosen at run time,
  `--target-cpu`, `Array.fast_sum`, `fast_mean`, `dot`, and `matmul`
  (ADR-0085, ADR-0086). Counted loops over lists of numbers run with
  one range check at entry and vectorize, at the speed of the same loops
  in Rust. The `simd` module has float lane values `F64x2`,
  `F64x4`, `F32x4`, and `F32x8` (ADR-0087), and `range` loops with a
  literal step count on plain integers.
- Gap work after the first table (2026-11-11): stepped loops have one
  test in each iteration and lane loads two entry guards, and `I64x2`
  and `I64x4` add checked `int64` lanes (ADR-0092). A float `matmul`
  runs in register tiles and on several threads with the same bits
  (ADR-0093).
- Gaps that stay: NumPy is about twice as fast at `matmul` on one
  thread because it fuses each multiply with its add. Rust is up to 1.5
  times faster on two lane kernels in a host-CPU build.
- Possible follow-ups: `int32` lanes, the joined integer check and
  `matmul` tiles on AArch64, lane loads from an `Array`, and counted
  loops over `Array` elements.

## The two 0.14.0 regressions (complete)

- Hello world grew 82 KB in 0.14.0 because `print` linked the code that
  turns a parsed `json.Value` into list and dict values. It renders from
  the tape now: 1,167,304 bytes down to 1,098,640 on `main`.
- Fifteen cross-language programs executed 2 to 6% more instructions.
  Four causes are fixed: a type lookup by name for every new list, a
  second storage test on every dict read, a value free that called two
  functions, and loop copies that stopped LLVM inlining a function with
  one call. The 30 programs execute 76,843M instructions, against 79,828M
  on 0.14.0 and 79,994M on 0.13.0. Details are in
  `2026-11-11-0.14-regressions.md`.
- Open: four programs stay 1 to 2% above 0.13.0, which is the cost of the
  smaller value header and the JSON tape.

## Six older compiler bugs (complete)

- Five programs the checker accepted and lowering refused, or the
  verifier could not prove, are fixed: a lambda that calls a method on a
  captured list's element, a local bound to a shared `match` binding, an
  `impl` for a union type, an explicit type argument naming the enclosing
  type parameter, and a `for` invariant that now holds after the loop.
  Details are in `2026-11-11-six-older-compiler-bugs.md`.
- A method call on a list element now works on the element in place:
  about 2,800 instructions down to 36 for a class of numbers and 92 for a
  class with a `str` field. Probes `element_mut_call` and
  `element_plain_mut_call` record it.
- Closed by "Call frame cost" below: the two probes were at 7.8 and 4.0
  times Rust because the method call was not inlined.

## Call frame cost (complete)

- A leaf with a `mut self` receiver or `mut` parameter gets a second body
  with no frame record, which direct calls with no write-through sink
  enter and LLVM inlines. A method that only touches scalar fields of a
  boxed receiver is a leaf too, and its caller skips the type tag checks.
- `element_mut_call` 94 to 34 instructions (2.8 times Rust),
  `element_plain_mut_call` 64 to 26 (1.6 times). Details are in
  `2026-11-11-call-frame-cost.md`.
- Open: a call of a function that is not a leaf still pays about 30
  instructions for its record (push, pop, and the stack accessor).

## Streaming I/O and a deeper standard library (in progress)

- Target: streamed HTTP bodies, line and chunk file reads, redirects,
  connection pooling, gzip, regex, date and time, HMAC, and a reference
  agent that streams a model reply, each measured against Python and
  Rust. Details are in `2026-11-10-streaming-io-and-stdlib.md`.
- Done: `fs.File.read_line`, `read_lines`, and `read_chunk`, the `gzip`
  module, `bytes.hmac_sha256`, and `bytes.constant_time_eq` (ADR-0073).
- Done: the `regex` module (ADR-0078) and the `time` module (ADR-0079).
- Done: the `http` client module (ADR-0082), which replaces
  `net.http_request_*`.
- Done: the reference streaming agent, `examples/agents/streaming_agent`.
  Its run against the live API is not exercised by the tests, which use
  the package's loopback stand-in.
- Done: `try file.read_line()` in a loop is faster than Python (155 ms
  against 250 ms for 2 million lines; Rust takes 90 ms).
- Done: the final benchmark pass, and direct runtime calls for `time` and
  `regex`. All four programs beat Python; against Rust `stream_io` is 2.0
  times, `http_stream` 1.5, `date_time` 1.9, and `regex_scan` 3.0.

## Release 0.14.0-preview (complete)

- Cut from `main` @ `33910bd` after the first steps of FFI v1 (#259) and
  trait objects (#261): compact JSON storage, the rest of lean values,
  associated-type bounds on
  classes, implementations, enums, and supertraits, `IntoIterator` for
  lists, the verification leftovers, and the `float32` soundness fix. 30
  programs 13.1 s -> 11.3 s against 0.13.0 with the same instruction
  count; `docdb` and `json_roundtrip` now beat Python. Published
  2026-11-11 (tag `3507f338` on `10d43c5e`, release run `43003654986`).
  Details are in `2026-11-10-v0.14.0-preview-release.md`.

## Trait objects (complete)

- `dyn Trait`: a value of any type that implements a trait, so a list can
  hold an open set of types. The ratified design is in
  `architecture_docs/27-trait-objects-design-checkpoint.md`; details and
  the remaining steps are in `2026-11-10-trait-objects.md`.
- Step 1 is done: the type, conversion at typed sites, calls dispatched
  on the held value, supertrait calls and upcasts, bounds, and the
  ownership rules, on both backends.
- Step 2 is done: `value as dyn Trait`, `dyn Iterator[T]` as a `for`
  source, and conversion from union values and bounded type parameters.
- The held type is exact: a conversion is its own MIR rvalue, so
  `float32` and `float64`, and `Cell[int64]` and `Cell[str]`, dispatch to
  their own implementations on both backends.
- Step 3 is done: `match` on a trait object with `case Type as name:`
  arms and a required catch-all, under a bare `match`, `match mut`, and
  `match own`.
- Step 4 is done: `Transfer` is a prelude marker trait. A trait with it
  as a supertrait admits only Transfer types, so its trait object
  crosses task and queue boundaries, and `T: Transfer` is a bound.
- Steps 5 and 6 are done: a loop lends each element, and a call picks
  its implementation from the class code in the box. The
  `trait_object_call` probe costs 34 instructions against Rust's 12
  (2.8x, was about 4,600), and a call runs 5 times faster than Python.
- Step 7 is done: `aura verify` follows a trait object made from a
  known type, the editor completes and resolves trait object calls, the
  book has section 10.5, and the decision is ADR-0081.
- Open, for every class and not only trait objects: a `mut self` call on
  a list element takes the element out and stores it back.

## Iterator bound and float64 gaps (complete)

- Target: the three gaps the 0.13 evaluation left. Details are in
  `2026-11-10-iterator-bound-and-float64-gaps.md`.
- Done: `list[T]` implements `IntoIterator[T]`, with two older bugs fixed
  on the way (imported generic impls rejected the caller's own classes;
  module-qualified calls lost bound-only type parameters).
- Done: false float claims fail fast in `aura verify` through sampled
  inputs.
- Done: enum and supertrait bounds name a trait with associated types. A
  subtrait inherits the associated types, and its implementation reads
  them from the supertrait's. Imported subtraits reach their supertrait's
  methods.

## docdb margin over Python (complete)

- Matched json field reads take the entry's tape node, entry loans that
  only append find their entry once, and `int64` dict keys are stored
  unboxed. docdb at 50k documents: 401 -> 334 ms against Python's 521 ms.
  Details are in `2026-10-30-beat-python.md`.

## FFI v1 (in progress)

- Target: wrap real C libraries. Plan and measurements are in
  `2026-11-10-ffi-v1.md`.
- Done: library linking from `[ffi]`, direct native calls, and the `symbol`
  clause (ADR-0074). `cstr` arguments and results, `mut` scalar
  out-parameters, and `Handle | None` and `mut Handle | None` parameters
  (ADR-0075). `ptr[T]` and `mut ptr[T]` array pointers over scalar lists
  (ADR-0076). `extern "C" class` structs by value and by pointer (ADR-0077).
  Named functions as C callbacks over scalars (ADR-0080). `drop`
  functions that release opaque handles (ADR-0083), and the
  `examples/packages/sqlite_notes` binding of SQLite.
- Remaining: `Array[T]` as a pointer, closures as callbacks, and structs
  or text in callbacks.

## Evaluation of the work since 0.13.0-preview (complete)

- #245 to #250 checked by hand; details and the gaps left are in
  `2026-11-09-evaluation-since-0.13.md`.
- Fixed: false `float32` proofs from the float rounding facts, and the
  solver restart from #247 (never merged; its test failed on Linux CI).

## Release 0.13.0-preview (complete)

- Cut from `main` @ `d95919d` after verification V4 (#237): Batch 8
  multicore runtime, Batch 9 generators and associated types, iterator
  and generator speed, verification V2 to V4, and the first JSON
  lean-values step. 30 programs 14.2 s -> 10.0 s against 0.12.0, 12%
  fewer instructions. Published 2026-11-09 (tag `9760010f` on
  `14f77d49`, release run `42593891467`). Details are in
  `2026-11-08-v0.13.0-preview-release.md`.

## Release 0.12.0-preview (complete)

- Cut from `main` after #216: contracts (V1), `for` over user iterators
  (9b), the prelude, unused `Result` as `AU2018`, `TaskGroup` only in
  `with`, and the book. No performance work; instruction counts match
  0.11.0. Published 2026-11-03 (tag `238a5080` on `56b36db8`, release
  run `41658873064`). Details are in
  `2026-11-03-v0.12.0-preview-release.md`.

## Rewrite the docs as a book (in progress)

- Target: docs that read like The Rust Programming Language book (John,
  2026-11-01). The new book is in `docs/book/`; details are in
  `2026-11-01-aura-book.md`.
- The book replaces `docs/learn/` and `tutorials/`; the home page,
  README, install pages and llms.txt point at it.

## Beat Python on the last slow benchmarks (in progress)

- Target: make `docdb`, `json_roundtrip`, `template_render` and
  `csv_aggregate` faster than Python, then speed up `regex_match`.
  Details are in `2026-10-30-beat-python.md`.
- Step 1a: read-only lookups find the entry once (`docdb` 1.88 -> 1.49 s,
  `json_roundtrip` 0.88 -> 0.69 s).
- Step 1b: `json.as_int` / `as_float` / `as_bool` results stay in words
  (`docdb` about 8% fewer instructions).
- Step 2a: single-pass `json.parse` with the serde parser as the error
  path (`json_roundtrip` 0.67 -> 0.59 s, parsing about 20% faster).
- Step 2b: lend list elements to borrowed call arguments in loops
  (element loop micro 648M -> 446M instructions).
- Step 3a: one-byte `replace` / `count` scan with memchr
  (`template_render` 1.06 -> 0.91 s).
- Step 3b: one-byte `split` scan, known ASCII flags in f-string parts
  (`csv_aggregate` 943M -> 880M instructions).
- Step 4a: new empty lists record their tag's shape, scalar pushes keep
  it (`regex_match` 1,434M -> 1,164M instructions, 0.59 -> 0.53 s).
- Released in 0.11.0-preview with the sequence builtins (ADR-0066) and
  the VS Code debugger (ADR-0067). Measured against 0.10.0 in the same
  passes on 2026-10-31, median of ten runs: all 30 programs 17.9 s ->
  16.4 s, median 3.9x -> 3.7x Rust, 0.40x Python, 25 programs faster than
  Python, none above 8x Rust. Still slower than Python: `csv_aggregate`
  (1.21x), `docdb` (2.36x), `file_io` (1.20x), `json_roundtrip` (1.55x),
  `template_render` (1.48x). Details are in
  `2026-10-31-v0.11.0-preview-release.md`.
- Released 0.11.0-preview: PR #206 merged as `02bacd62`. The annotated
  `v0.11.0-preview` tag (`5ea03b10`) was pushed on 2026-11-01, and Release
  run `41322156118` published the three archives, docs, VSIX, and
  `SHA256SUMS`, and extension 0.11.0 to the Marketplace and Open VSX.

## File I/O hand-off (complete)

- Target: make file calls as fast as Python's without ever running one on
  a worker thread (John, 2026-10-30: no stalled workers, nothing
  Linux-only). John chose the cheaper pool hand-off over running small
  calls inline. Done in PR #198. Details are in
  `2026-10-30-file-io-handoff.md`.

## Rust speed Phase 5: values out of boxes (complete)

Plan approved 2026-10-29 (all defaults; the release after this phase is
0.10.0-preview, with Linux timings only).

- Step 5a: boxes remember the tag last applied through a tag cell
  (`OpaqueValue::shape_tag`), generated code skips a repeated tag with a
  load and compare, writes clear it, and directly dispatched methods keep
  `self` untagged. regex_match -9.9% instructions (gate -20% missed),
  interpreter -13.7%, binary_trees +2.1% (box 192 -> 208 bytes). Details
  are in `2026-10-29-rust-speed-5a-tags.md`.
- Step 5b: `str.from_bytes(bytes[a:b])` makes no slice when the call
  right after the slice is its only reader (`lookups::text_byte_slices`,
  `aura_direct_str_from_byte_slice`), and a `Result` slot keeps the text
  or null when the `Err` arm binds nothing; a slot moved by `match own`
  stays a slot. sql_engine tokenizer -55% (gate 50% met), sql_engine
  -26.7%, mini_browser -8.4%, no program +1%. The two-word `str` the plan
  named was not needed for the gate and is not done. Details are in
  `2026-10-29-rust-speed-5b-text-from-bytes.md`.
- Step 5c: number parses (`parse_int32`, `parse_int64`, `parse_float64`)
  matched with an `Err` arm that binds nothing keep the number's box or
  null in a `Result` slot (`aura_direct_parse_number_ok`). csv_aggregate
  -6.6% (gate 15% missed), sql_engine unchanged (gate 15% missed). Neither
  program spends much on runtime results after 5b: csv_aggregate's cost
  is splitting and formatting, and sql_engine's is list appends through
  instance fields, which always take the runtime path (5e). Details are
  in `2026-10-30-rust-speed-5c-number-parses.md`.
- Step 5d: payload-free variants are one frozen box per layout and
  variant (`EnumLayout::unit_box`, freed at program end with the module
  constants), fields and payloads adopt frozen boxes without copying, a
  new typed variant's box records its type's tag as its shape, layout
  blocks of up to 128 bytes come from a per-thread pool
  (`native_block_pool.rs`), and the box cache keeps 1,024 boxes.
  binary_trees -48% instructions at depth 12, about 3.8x Rust wall time at
  depth 14 (gate 4x met); interpreter unchanged (gate -20% missed: its
  cost is `dict[str]` variable lookups, not enums). No thin-block value
  representation and no cache-format bump. Details are in
  `2026-10-30-rust-speed-5d-enums.md`.
- Step 5e: comparisons and `bool`/integer reads (`in`, `len`,
  `starts_with`, `contains_key`, ...) read box fields of in-place
  instances where they lie (`reads_operands_only`, borrowed join in
  `load_class_place`; the runtime path's copy is released after the
  rvalue). mini_browser -16.9% instructions, about 5.5x Rust wall time
  (gate 4x missed: element paths are 10.7% and list field appends ~8%);
  template_render unchanged (gate -15% missed: its field reads are
  element paths, 5f). Details are in
  `2026-10-30-rust-speed-5e-field-reads.md`.
- Step 5f: element loans followed for field reads and read-only lends of
  a read-only class-element view (`native_loan_projection`), `str`
  elements of list fields copied from the field box with an inline index
  check (`load_field_str_element`, `check_field_list_index`), and
  runtime add ops on an element receiver done on the element's box
  (`added_receiver_loan`, `add_to_native_element`; other view receivers
  take the element out instead of copying it). graph_paths -47%,
  template_render -25% (so the 5e template_render gate of -15% is met
  here), mini_browser -20%, sql_engine -5.5%, lru_cache -5.1%. Path walks
  now: mini_browser 0%, template_render 4%, graph_paths 0%, docdb 30%
  (gate under 2% MISSED for docdb and template_render: their walks are
  payload views of `json.Value` and dict lookups). Details are in
  `2026-10-30-rust-speed-5f-element-paths.md`.
- Step 5g: global allocator in the runtime (`native_allocator.rs`):
  per-thread free lists per 16-byte class up to 1 KiB (1,024 each),
  new blocks cut from 64 KiB chunks, half of a full list and all of an
  ending thread's blocks go to spin-locked shared lists. The 5d block
  pool and the box cache are removed (A/B neutral to -2.4%). Allocator
  share of instructions (malloc.c plus the `__rust_alloc` shims) now
  under 3% in 29 of 30 programs; file_io 5.8% (gate under 5% MISSED
  there only: a 0.7M-instruction program whose remaining cost is libc's
  own startup allocations). order_book -30%, spreadsheet -18%,
  graph_paths -17%, json_roundtrip -15%, sql_engine -9.5%. Details are in
  `2026-10-30-rust-speed-5g-allocator.md`.
- Step 5i (added for 0.10 at John's request, 2026-10-30): borrowed reads
  for `sql_engine`. Box fields passed to calls that only borrow or take
  scalars go where they lie; a `match` on a read-only nested element loan
  is followed in the element's box; a lent element read no longer gives
  up because the function also loans the list mutably. sql_engine
  377.9M -> 282.4M instructions at check size (-25%), 5.8G -> 2.2G at
  bench size, wall 0.80 -> about 0.33 s; graph_paths -20%, task_pool
  -11%, spreadsheet -8%; others within 1%. Details are in
  `2026-10-30-rust-speed-5i-borrowed-reads.md`.
- Step 5h: re-measured and prepared the 0.10.0 preview release after 5i.
  Both compilers on the same container on 2026-10-30, median of ten runs
  pooled from two passes: all 30 programs 26.1 s (0.9.0) -> 20.9 s,
  median 4.6x -> 3.9x Rust and 0.50x -> 0.40x Python, 25 programs faster
  than Python (22), one program above 8x Rust (four): `regex_match` 8.6x.
  `sql_engine` 21.8x -> 5.9x. Phase gates MISSED: median 3x (3.9x) and no
  program above 8x (`regex_match` 8.6x). Details are in
  `2026-10-30-v0.10.0-preview-release.md`.
- Released 0.10.0-preview: PR #196 merged as `b85dacdc`. The annotated
  `v0.10.0-preview` tag (`dd81f4de`) was pushed on 2026-10-30, and Release
  run `41086318039` published the three archives, docs, VSIX, and
  `SHA256SUMS`, and extension 0.10.0 to the Marketplace and Open VSX.

## Aura 0.9.0 preview release (complete)

- Target: release 0.9.0 after phases 2 to 4 of the Rust-speed plan. John
  accepted `task_pool` at 2.4x Rust and asked to release without the Mac
  re-timing on 2026-10-29. Details are in
  `2026-10-29-v0.9.0-preview-release.md`.
- The 30 cross-language programs take 23.5 s instead of 147 s; the median
  is 4.6 times Rust instead of 16 and 0.53 times Python instead of 2.7.
- Merged as PR #186 (`b53a7ee9`) after hosted CI passed on Linux and
  macOS. The annotated `v0.9.0-preview` tag (`16282942`) was pushed on
  2026-10-29, and Release run `40952894283` published the three archives,
  docs, VSIX, and `SHA256SUMS`, and extension 0.9.0 to the Marketplace and
  Open VSX.
- `VSCE_PAT` must be an org-scoped token before 2026-12-01.

## Aura 0.8.0 preview release (complete)

- Target: release 0.8.0 after Phase 1 of the Rust-speed plan, as the plan
  John approved on 2026-10-26 says. Details are in
  `2026-10-27-v0.8.0-preview-release.md`.
- Phase 1 steps 1a to 1h are merged (#146 to #148, #151, #153 to #155,
  #157). The 30 cross-language programs take 147 s instead of 227 s, and
  the median is 16 times Rust instead of 35. `task_pool` is slower and
  waits on Phase 4.
- Merged as PR #160 (`f3b19e0f`) after hosted CI passed on Linux and
  macOS. The annotated `v0.8.0-preview` tag (`3fc233e1`) was pushed on
  2026-10-27, and Release run `40478789841` published the three archives,
  docs, VSIX, and `SHA256SUMS`, and extension 0.8.0 to the Marketplace and
  Open VSX.
- `VSCE_PAT` must be an org-scoped token before 2026-12-01.

## Rust speed Phase 2: typed native layouts (in progress)

- Target: give every concrete type a fixed native layout so native reads
  borrow in place instead of copying boxed values (Phase 2 of the plan
  John approved on 2026-10-26, steps 2a to 2k, one PR each). The design
  is in `architecture_docs/24-typed-layouts-design-note.md`.
- Step 2a: the shared layout builder (`aura-core` `layout`), the module
  layout plan (`mir_layout.rs`), layout descriptors, and the runtime
  converters (`native_typed_layout.rs`). No generated code changes.
  Details are in `2026-10-26-rust-speed-2a-layout-plan.md`.
- Step 2b: native builds copy each generic user function for the concrete
  type arguments its calls use (`mir_specialize.rs`), and member calls and
  `with` exits resolve to the copies. Details are in
  `2026-10-26-rust-speed-2b-specialized-generics.md`.
- Step 2c: plain records, classes whose fields are all one-word scalars
  or other plain records, stay in their layouts in lists; indexing,
  `append`, and indexed assignment read and write the fields in place, and
  boxing, unboxing, and record field reads take one runtime call. `pop()`
  on a list of scalars runs in native code. Details are in
  `2026-10-26-rust-speed-2c-plain-records.md`.
- Step 2d: a `list[float32]` stores 4-byte elements and prints `float32`
  digits, and native code lends list elements to reads that only read
  them instead of copying them (`ListElements::Boxes`,
  `aura_direct_vec_lend`, `native_codegen_elements.rs`). Details are in
  `2026-10-26-rust-speed-2d-list-buffers.md`.
- Step 2e part 1: class instances that native code builds keep their
  fields in the class's layout (`InstanceFields::Typed`,
  `native_class_layouts.rs`); generated code reads and writes scalar
  fields in the block, lends a field's box to one runtime operation, and
  builds an instance with one call (`native_codegen_classes.rs`). Details
  are in `2026-10-27-rust-speed-2e-class-layouts.md`.
- Step 2e part 2: generated code follows an element loan such as
  `counters[i].count += 1` or `self.levels[p].append(v)` to its place in
  the element's box or the list's storage, and only while the list's
  storage is its own; appended class instances keep their boxes in the
  list (`native_codegen_element_loans.rs`). Details are in
  `2026-10-27-rust-speed-2e-element-loans.md`.
- Step 2e parts 3 and 4: elements of lists held in fields stay lent past
  the field's `EndLend`, a typed empty list starts in its element form
  with its tag in one call, appended lists, dicts, and sets keep their
  boxes, and layout descriptors carry the compiler's offsets so the
  runtime links no layout builder. Details are in
  `2026-10-27-rust-speed-2e-nested-reads.md`. The 2e gates are not met;
  the rest is calls (Phase 4a), drops (2h), tags (2j), and `Result`
  values (2f, 2g).
- Step 2f: variants of program-defined enums keep their payloads in the
  enum's layout (`VariantPayloads::Typed`, `native_enum_layouts.rs`);
  generated code tests a variant by its index, reads scalar payloads in
  place, and shares payload boxes instead of copying them
  (`native_codegen_enums.rs`), and skips tags on boxes that already carry
  them (`native_codegen_shapes.rs`). A `float32` field or payload prints
  as `float32` on both backends. Details are in
  `2026-10-27-rust-speed-2f-enum-layouts.md`. The 2f gates are not met
  (`binary_trees` 3.2x Rust, `interpreter` 12.6x); the rest is boxes and
  drops (2h), tags (2j), and calls (Phase 4a).
- Step 2g: a union value shares its type (`Arc<Type>`), optional results
  of runtime helpers come from per-thread tables, generated code moves a
  union's payload out of a box it owns, and a `Result` that generated
  code builds uses the typed enum layout of 2f. An erased generic call
  whose union result collapses converts it at the call site, which fixes
  a native AU4001 trap. Details are in
  `2026-10-27-rust-speed-2g-unions-result.md`. The 2g gate is met apart
  from moving the line out of `read_line`'s `str | None` box (1.2% of
  `pubsub_broker`): `kv_server` -39%, `pubsub_broker` -36%, `bank_ledger`
  -26%.
- Step 2h part 1: a function that only direct calls reach reads its
  shared arguments and shared `self` where the caller holds them, with no
  retain at the call and no release at its end. The ownership pass
  records those functions in the module (`MirModule.borrowing`), and the
  ownership checker refuses a recorded function another call could
  reach. Retains across the 30 programs fall 34%; `sql_engine` and
  `lru_cache` run 17% fewer instructions. Details are in
  `2026-10-27-rust-speed-2h-shared-arguments.md`.
- Step 2h part 2: a whole local or `mut` parameter passed to a `mut`
  parameter or `mut self` receiver of a named call or statically
  dispatched method moves into the call, and the write-back refills it
  (`ownership::moved_writebacks`), so the call takes no reference and the
  write-back drops none. Retains across the 30 programs: 1,062,951 before
  2h, 696,205 after part 1, 400,936 after part 2. Details are in
  `2026-10-27-rust-speed-2h-mutable-arguments.md`.
- Step 2h part 3: every receiver store-back after a runtime collection
  write skips the store for a whole local that is not a view or under a
  cleanup (`store_receiver_back`), since the helpers change the box in
  place. Retains across the 30 programs: 326,693; `astar_pathfinding`
  -10% instructions, `graph_paths` -4%. Details are in
  `2026-10-27-rust-speed-2h-collection-writes.md`.
- Step 2h part 4: a variant payload that only binds a name is read
  straight into the binding, a payload ignored with `_` is not read, and
  native code lends a payload binding that is only read the box its
  variant holds (`elements::lent_payload_reads`), taking a reference
  only where the scrutinee may change or go away. Also fixes a stack
  overflow in the unreachable-arm check on recursive enums. Retains
  across the 30 programs: 87,876; `interpreter` -11% instructions,
  `binary_trees` -9.5%. Details are in
  `2026-10-27-rust-speed-2h-payload-bindings.md`.
- Step 2h part 5: `abs`, `min`, `max`, `sqrt`, and `round` on number
  locals and literals compute in words (`native_codegen_math.rs`, new
  word helper `aura_direct_round_f64`), and the element-path probe and
  store return nothing. Boxes across the 30 programs: 1,886,045 to
  1,523,899; `image_filters` -93% instructions, `nbody` -49%,
  `raytracer` -34%, `astar_pathfinding` -33%. Details are in
  `2026-10-27-rust-speed-2h-scalar-math.md`.
- Step 2h part 6: leak, failure, and cancellation cleanup tests
  (`crates/aura/tests/cleanup_leaks.rs`). The `AURA_RUNTIME_STATS=1`
  line reports `freed_boxes` and comes after the module constants are
  freed. Every one of the 30 programs and the 705 run-pass fixtures ends
  with no box left. Details are in
  `2026-10-27-rust-speed-2h-cleanup-tests.md`.
- Step 2h parts 7 to 9: an element loan whose key is copied from a
  place nothing changes until the loan ends borrows the place
  (`select_with_unchanged_places` in `mir_ownership.rs`) and native code
  lends it the key; a scalar found by `get` is read out of the found box;
  plain named callbacks of `sort(key=...)`, `map`, and `filter` are
  called by name (`vec_callback_target`); a read of a union member's
  payload loan is a lent payload (`union_payload_loans`). Retains across
  the 30 programs: 87,876 to 16,507. Details are in
  `2026-10-27-rust-speed-2h-lookup-keys.md`.
- Step 2h gate: the cleanup tests pass, and retains across the 30
  programs are 98.4% below 2g (1,062,951 to 16,507). 28 of the 30 drop at
  least 90%; pubsub_broker drops 89.1% (the rest is `get` copying a
  subscriber list) and task_pool has almost none to begin with.
- Step 2i parts 1 and 2: a run-pass fixture and a cleanup test send typed
  values through queues, task arguments, closures, `select`, and task
  results on both backends. A boxed `copy class` value keeps its bytes in
  its class's layout (`box_plain_record`, `unbox_plain_record` in
  `native_codegen_plain.rs`), list literals of scalars and records push
  their bits, and `ListElements::push_plain` starts an empty list in the
  record layout. Details are in
  `2026-10-27-rust-speed-2i-typed-transfers.md`.
- Step 2i part 3: a task argument whose box the argument buffer alone
  holds moves to the child unshared (`direct_task_arg_hands_over`,
  `claim_direct_task_args`), and the emitter hands a temporary's
  reference to the buffer (`ArgBufferStoreOwned`). A probe of 2,000 tasks
  reading moved records and lists drops from 489.2M to 99.8M
  instructions.
- Step 2i part 4: a module constant is built and tagged once and then
  frozen (`freeze_direct_value`): a static lock marker and a count of
  `1 << 30` make every retain, release, share, and claim pass it by,
  reads take no lock, and a write is a runtime error. A read loads the
  constant from a per-constant word (`aura_direct_module_constant` now
  takes the word, a tag cell, and the type). A probe reading list and
  `dict` constants in loops and tasks drops from 47.8M to 14.2M
  instructions; the 30 programs run 0.1% to 1.1% more.
- Step 2i merged (#173).
- Step 2j: the `AURA_RUNTIME_STATS` line counts `conversions`; runtime
  scalar appends store bits (`push_scalar_bits`); write-backs, moved
  arguments, and mutable parameters keep their type tags
  (`native_codegen_shapes.rs`); a non-Copy class keeps enum and union
  fields in boxes (`LayoutBuilder::boxed_class_layout`); `match own`
  moves typed payload boxes (`owned_element_box`); `pop()` of a record
  list reads the record in place (`emit_plain_list_pop`). Gate: 29 of 30
  programs convert nothing, `mini_browser` 20 times a run. nbody -33%,
  astar -18%, graph_paths -15%, interpreter -12%, regex -11%. Details
  are in `2026-10-28-rust-speed-2j-conversions.md`.
- Step 2j merged (#174).
- Step 2k: deleted `aura_direct_vec_pop_in_place`,
  `aura_direct_vec_remove_in_place`, and `aura_direct_set_remove_in_place`
  (replaced by the shared collection operation), `TypedPayloads::unshare_boxes`,
  and `list_elements::int64_bits`. Re-measured: 30 programs 147 s -> 48.5 s,
  median 16x -> 8.2x Rust. Gate missed: only `hashing` is within its final
  target. Details are in `2026-10-28-rust-speed-2k-remeasure.md`.
- Phase 2 complete. Next: Phase 3 (strings, dicts, and JSON).
- Step 3a: `str` text is `aura_runtime::text::Text` (ASCII flag, up to 29
  bytes inline); element paths parse without allocating; string helpers
  read in place; read-only element views passed to borrowing parameters,
  and nested selections inside them, hand over the element's box
  (`native_codegen_element_loans.rs`); byte-codec results use static
  names; `str` gets no type tag. sql_engine -40%, word_freq -19%,
  template_render -19%, csv_aggregate -17%, mini_browser -16%. Gate
  missed: `str_slice` probe 457 instructions (target 300). Details are in
  `2026-10-28-rust-speed-3a-strings.md`.
- Step 3c part 1: calls hand mutable write-through sinks to the runtime
  only when one is live (`install_direct_mutable_sinks` branches on the OR
  of the sinks), so `mut` argument calls keep the inline frame push;
  `int64` dict entries updated through a `match mut ... lookup` are loaned
  by slot (`aura_direct_map_value_slot*`, `LoanPlace::MapValue`).
  raytracer -70%, hashing -69%, interpreter -49%, graph_paths -38%,
  lru_cache -36%. Gate (word_freq, lru_cache at most 2x Rust) not yet
  met: 4.4x and 3.9x by instructions at 50,000. Details are in
  `2026-10-28-rust-speed-3c-entry-loans.md`.
- Step 3d part 1: string operations read in place (`Text::concat` for
  `str + str`, `aura_direct_string_affix_literal` for literal
  `starts_with`/`ends_with`/`contains` arguments, `replace` through
  `memmem` without copying its operands, `aura_direct_string_from_view` and
  `aura_direct_vec_str_element` for `list[str]` element copies with the
  following `clone()` dropped, inline texts from literals, `format_begin`,
  `split_whitespace`, `lines`, and ASCII case maps). word_freq -26%,
  sort_records -15%, template_render -13%. Details are in
  `2026-10-28-rust-speed-3d-strings-in-place.md`.
- Step 3b: f-strings append `str` parts in place
  (`aura_direct_format_push_value` fast path), `int64` parts with a spec
  format from the word (`aura_direct_format_push_i64_formatted`), literal
  `replace` arguments need no boxes (`aura_direct_string_replace_literal`),
  and `list[str]` literals push their texts directly
  (`aura_direct_vec_push_str_literal`). template_render -30%, text_diff
  -24%. Details are in `2026-10-28-rust-speed-3b-format-buffers.md`.
- Step 3c part 2: a `contains_key` test whose `true` branch starts an
  entry loan of the same key shares one probe with it
  (`fused_entry_probes`, `aura_direct_map_probe_slot`), and `int64` dict
  values are stored from their word (`aura_direct_map_set_index_int64`).
  lru_cache -8%, interpreter -7%. Details are in
  `2026-10-28-rust-speed-3c-probe-once.md`.
- Step 3e: `json.parse` builds the runtime `json.Value` directly
  (`json_codec::JsonTree`, `RuntimeJson`), `json.dumps` writes from the
  runtime value (`json_dumps_runtime_direct`, which leaves every failure
  to the tree path), a parse that succeeds skips the syntax and number
  passes, and copying a `json.Value` shares its collections instead of
  rebuilding the tree. json_roundtrip -26%, pubsub_broker -13%, docdb
  -10%. Gate missed. Details are in `2026-10-28-rust-speed-3e-json.md`.
- Step 4a: the frame push and pop each check one header word (the
  runtime keeps `limit` at 0 and `pop_floor` at `usize::MAX` while the
  stack's flags are set), frame stack accesses carry TBAA tags
  (`AliasClass`), and codegen units link by the functions a body calls
  rather than every function it imports, so small same-unit callees stay
  internal and inline. `call` probe 37 -> 12 instructions; raytracer -5%.
  Gate missed (8 instructions; binary_trees and interpreter targets). Details are in
  `2026-10-28-rust-speed-4a-call-path.md`.
- Step 4b: TCP and Unix stream `read_line` reads 4 KB chunks into a
  per-socket `ReadAheadBuffer` that every other read drains first, and
  waits before reading after a short read; the reactor keeps descriptors
  registered while idle and re-arms them with `reregister`, registering
  afresh when that reports the descriptor gone. kv_server 1.6x -> 1.2x
  Rust (gate met), pubsub_broker 2.4x -> about 1.45x (gate missed: the
  rest is the broker's string and list work). Details are in
  `2026-10-29-rust-speed-4b-socket-reads.md`.
- Step 4c: HTTP head parsing, chunked decoding, and request/response
  rendering run on the calling task (`run_http_step_before`) instead of
  the protocol-step service, without copying the buffer; TCP connects to
  a literal `SocketAddr` use a nonblocking mio connect and a reactor wait
  (`connect_address_before`). http_api 3.2x -> 1.1x Rust (gate met).
  Details are in `2026-10-29-rust-speed-4c-http.md`.
- Step 4d: queue receives matched only on `Item` keep the item's box or
  null (receive slots in `native_codegen_lookups.rs`, `_item` helpers),
  discarded `put` results build no `Result`
  (`aura_direct_channel_send_discarded`), tasks remember the queues they
  registered with, a queue's only receiver yields every 32 receives, the
  reactor inbox wakes a poller only while it is blocked, and idle workers
  spin up to 50 us. task_pool 9.9x -> 2.5x Rust (gate 1.5x missed with
  four workers; 1.4x with one). Details are in
  `2026-10-29-rust-speed-4d-queues.md`.

## Aura 0.7.1 preview release (complete)

- Target: release 0.7.1 with the AuraDB regression fixes and the 0.7.0
  security review fixes, as John asked on 2026-10-25.
- Release preparation bumps every package to 0.7.1. Details are in
  `2026-10-25-v0.7.1-preview-release.md`.
- Merged as PR #143 (`57ca4688`) after hosted CI passed on Linux and
  macOS. The annotated `v0.7.1-preview` tag (`e6df10ba`) was pushed on
  2026-10-25, and Release run `40231220392` published the three archives,
  docs, VSIX, and `SHA256SUMS`, and extension 0.7.1 to the Marketplace and
  Open VSX.
- `VSCE_PAT` must be an org-scoped token before 2026-12-01.

## AuraDB regressions in 0.7.0 (complete)

- Target: fix the 0.7.0 slowdowns John's AuraDB benchmark found, single
  inserts and updates above all. Details are in
  `2026-10-25-auradb-lending-regression.md`.
- Done: the lending pass no longer reads a recursive enum such as
  `json.Value` as one that might hold a class instance, so fields are lent
  again. Every AuraDB operation takes fewer instructions than on 0.6.0.
- Done: short JSON parses stay on the calling task, and union values,
  tagged generic values, and lent fields cost less. AuraDB's
  `doc_from_json` matches Python, and scans and open take about a third
  and a half fewer instructions. Details are in
  `2026-10-25-auradb-python-gap.md`.
- Merged as PRs #139 (`4fd0e232`) and #142 (`1f5c1374`). They ship in
  0.7.1.
- Remaining: a Mac run of the fixed build, and the gaps that note lists
  (lent dict-items loops, per-iteration field lends, retagging).

## Aura 0.7.0 security review and bug hunt (complete)

- Target: review the released 0.7.0 preview for security issues and bugs,
  and fix what turns up. Details are in
  `2026-10-25-v0.7.0-security-review.md`.
- Done: stack probes for large native frames, native `with` exit fixes
  (body trap stays primary, exit order kept after a refresh, and every
  remaining exit runs after one traps, as John decided), language server
  compiler path hardening, private build temporaries.
- Verification: new run-fail fixtures fail on 0.7.0 native and pass now.
  Local suites pass.
- Merged as PRs #140 (`ac8327c0`) and #141 (`404605a9`). They ship in
  0.7.1. The follow-ups are listed in the note.

## Aura 0.7.0 preview release (complete)

- Target: release 0.7.0-preview with phase 2 of Batch 7. This is step 12
  of the Batch 7 delivery plan.
- Done: versions, docs, and CHANGELOG moved to 0.7.0. Details are in
  `2026-10-25-v0.7.0-preview-release.md`.
- Verification: local release checks pass. On Linux, all six phase 2
  programs meet their targets by instruction count, and both build targets
  are met. Hosted CI runs on the release PR.
- Merged as PR #138 (`ab1c970e`). John chose to skip the Mac14,9
  re-timing. The `v0.7.0-preview` tag was pushed on 2026-10-25, and the
  Release workflow published the archives, docs, VSIX, and extension
  0.7.0.

## Batch 7 step 11: LLVM as the only native backend (complete)

- Target: remove the Cranelift code generator so LLVM 22 is the only
  native backend, as John decided on 2026-10-24. The MIR interpreter
  stays for `aura run` and parity. Details are in
  `2026-10-24-batch-7-step-11-remove-cranelift.md`.
- Measured first: a cold reference agent build takes 1.89 s on LLVM and
  0.79 s on Cranelift, over the 1.5 s phase 2 target. Hello world meets
  its 0.6 s target on both. 11d closes the gap.
- Done: 11a. The emitter tests that pin what the emitter defines and
  calls read the object before LLVM optimizes it, so they hold on both
  code generators.
- Done: 11b. Release archives build `aura` with LLVM on all three
  runners, Intel Macs included. A new check fails a release `aura` that
  loads a library users may lack, such as Homebrew's zstd. The macOS
  steps are unverified until CI and the Release workflow run them.
- Done: 11c. Cranelift, its five crates, the `llvm` feature, and
  `AURA_NATIVE_CODEGEN` are gone. The parity matrix compares LLVM with the
  MIR interpreter, the native cache format is v10, and the size gate
  checks that no user program links LLVM. `aura` is 66.3 MB on Linux.
- Done: 11d. Large programs split into codegen units that LLVM
  optimizes and writes on parallel threads. A cold reference agent build
  takes 0.96 s, inside the 1.5 s target. Small programs stay one unit and
  build byte-identical executables. Details are in
  `2026-10-24-batch-7-step-11d-parallel-codegen.md`.
- Done: merged in PRs #136 and #137. The 0.7.0 release is the first
  Release workflow run, which confirms the macOS archives.

## Sequence builtins and slice steps (complete)

- `sorted`, `reversed`, `list`, list `+`, `*`, and `+=`, and stepped
  slices for lists, spans, and `str`, specified in ADR-0066 at John's
  request on 2026-10-31. Details are in
  `2026-10-31-sequence-builtins.md`.

## Collection reduction builtins (complete)

- `sum`, `any`, `all`, collection `min`/`max`, and variadic `min`/`max`,
  specified in ADR-0065 at John's request on 2026-10-23. A local binding
  now shadows a builtin function name. Details are in
  `2026-10-23-collection-reduction-builtins.md`.

## Editor experience pass (complete)

- Target: fix every gap John listed for the VS Code extension and language
  server on 2026-10-23. Details are in `2026-10-23-editor-experience.md`.
- Done: merged in PRs #119, #121, #123, #124, and #125.
- Next: a debugger, which needs DWARF from the LLVM backend. Done: see
  "VS Code debugger" below.

## VS Code debugger (complete)

- `aura build --debug` and the extension's `aura` debug type through
  `lldb-dap`, at John's request on 2026-10-31, specified in ADR-0067.
  Details are in `2026-10-31-vs-code-debugger.md`.

## Batch 7 step 8: semantics in MIR (in progress)

- Target: move the direct emitter's semantic decisions into MIR before the
  LLVM emitter, as John chose on 2026-10-21. Value layout stays in the
  backend. The sub-steps are in the checkpoint's Step 8 section.
- Done: 8a, repeatable native builds, merged in PR #101. Details are in
  `2026-10-21-batch-7-step-8a-repeatable-builds.md`.
- Done: 8b, one runtime ABI table, merged in PR #102. Details are in
  `2026-10-21-batch-7-step-8b-runtime-abi-table.md`.
- Done: 8c, complete local types in MIR, merged in PR #103. Details are in
  `2026-10-21-batch-7-step-8c-local-types.md`.
- Done: 8d, resolved runtime operations, in four PRs. PR 1, merged in
  PR #104, moved resource handles, Rng, scalar and value members. PR 2,
  merged in PR #105, moved named built-in calls, `print` kinds, f-string
  part kinds, and host builtins. PR 3, PR #106, moved `str`, `Queue`,
  `Task`, and `TaskGroup` members. PR 4, PR #107, moved `list`, `dict`,
  `set`, and `Array` members, slices, and spans. Details are in
  `2026-10-21-batch-7-step-8d1-runtime-ops.md`,
  `2026-10-21-batch-7-step-8d2-named-calls.md`,
  `2026-10-21-batch-7-step-8d3-str-queues-tasks.md`, and
  `2026-10-21-batch-7-step-8d4-collections.md`.
- In progress: 8e, explicit ownership in MIR, in four PRs. PR 1, merged
  in PR #108, adds the vocabulary with no change to emitted objects:
  `Retain`, `Release`, `try` releases, the module ownership flag, Copy
  marks on classes and enums, the operand-role table, and runtime op
  argument ownership. It also stops a runtime helper from emptying a
  shared box, and adds retain, release, and clone counters. PR 2 adds the
  ownership pass and checker in shadow mode: lowering states every retain
  and release, both boundaries check them, and the emitter still ignores
  them. PR 2 merged as PR #109. PR 3 switches the emitter: the pass
  cancels retain and release pairs into moves, and native code releases
  each value where MIR does. PR 4 moves lending into MIR as `Lend` and
  `EndLend`, borrows the receivers the emitter reads in place, and makes
  each `Retain` where MIR states it. Details are in
  `2026-10-22-batch-7-step-8e1-ownership-vocabulary.md`,
  `2026-10-22-batch-7-step-8e2-ownership-pass.md`,
  `2026-10-22-batch-7-step-8e3-emitter-ownership.md`, and
  `2026-10-22-batch-7-step-8e4-transfers-and-lending.md`.
- In progress: 8f, explicit access and arithmetic checks. Each numeric
  operation names its trap, and the reads, advances, and element loans an
  `IndexInRange` covers are unchecked MIR forms. The emitter's
  proven-access state is gone, the ownership pass no longer glues a fact
  to its read, and emitted objects are byte-identical. `aura run` skips
  the checks pass and starts no slower. Details are in
  `2026-10-22-batch-7-step-8f-explicit-checks.md`.
- Done: 8g, measurement, on a branch from 8f. The emitter went from 24,480
  lines at `v0.6.0-preview` to 16,524. Of those, 1,612 lines still make
  semantic decisions, most of them method resolution and dispatch. Builds
  are no slower and runtime is unchanged. Hashing the runtime archive
  dominates `aura build` on this host. The checkpoint's Step 8 Results
  section has the numbers. Details are in
  `2026-10-22-batch-7-step-8g-measure.md`.
- Done: 8h part 1. It binds each runtime op call's arguments in MIR, in
  parameter order with every default filled in, and records each generic
  call's type arguments. It also resolves a number method with an `Array`
  argument in MIR. Objects are byte-identical, and the emitter shrinks
  from 14,942 to 14,600 lines. Details are in
  `2026-10-23-batch-7-step-8h1-arguments.md`.
- Done: 8h part 2, merged as PR #115. Each member call names its
  `MethodDispatch`, each `try` its `From` method, and each `with` cleanup
  its callee. The
  validator keys container mutations on runtime ops, which fixes a class
  method named like one. Objects are byte-identical, and the emitter
  shrinks from 14,600 to 14,202 lines. Details are in
  `2026-10-23-batch-7-step-8h2-methods-and-cleanups.md`. Next: step 9.
- Done: faster repeat builds, found by 8g. `aura build` takes the runtime
  archive's digest from the identity memo while the archive's file stamp
  holds, instead of hashing 62 MB every build. Repeat builds of hello
  world drop from 0.66 s to 0.35 s on Linux. Details are in
  `2026-10-23-faster-builds-runtime-digest.md`.
- Done: faster cold builds. The native cache hashes the runtime archive
  with BLAKE3 instead of SHA-256, 16 ms instead of 340 ms here, so a
  first build of hello world into an empty cache drops from about 0.75 s
  to 0.45 s. Details are in `2026-10-23-faster-cold-builds-blake3.md`.
- Done: 9a, merged as PR #120. The emitter reaches Cranelift only
  through `ModuleBackend` and `FunctionBackend`, with Cranelift as the
  only implementation. Objects are byte-identical.
  Details are in `2026-10-23-batch-7-step-9a-backend-interface.md`.
- Done: 9b, the LLVM code generator, merged as PR #126. An `aura`
  built with the `llvm` feature implements both traits with LLVM 22 through inkwell, and
  `AURA_NATIVE_CODEGEN=llvm` selects it. The whole parity matrix passes on
  LLVM, and CI installs LLVM 22.1.2 and runs it. Details are in
  `2026-10-23-batch-7-step-9b-llvm-backend.md`.
- Done: 9c, LLVM tuned and measured, merged as PR #127. LLVM runs
  `default<O3>`, puts each function in its own ELF section, and passes the size gates and the
  repeat-build test. It runs the six phase targets in 0.4% to 42% fewer
  instructions than Cranelift. Details are in
  `2026-10-23-batch-7-step-9c-llvm-tuning.md`.
- In progress: 10a, the frame stack fast path. Generated code pushes and
  pops frames on the task's frame stack inline, on both code generators.
  `fib(30)` runs in 115 million instructions on LLVM instead of 484
  million, 2.9 times Rust. Details are in
  `2026-10-23-batch-7-step-10a-frame-fast-path.md`.
- In progress: 10b, the ownership ledger. Each task links the values it
  owns through their headers instead of a hash map, and generated code
  retains and releases them in place. A small per-thread cache reuses
  freed value boxes. With LLVM, `dict_build_get` drops 18% and
  `record_field_reads` 17%, short of the plan's 25%. Details are in
  `2026-10-23-batch-7-step-10b-ownership-ledger.md`.
- In progress: 10d, lookups and variants. Native code keeps a `dict`
  lookup's found value without a `Lookup` box, reads scalar payloads in
  place, shares enum names, and keeps each type tag in a static cell.
  With LLVM, `dict_build_get` runs at 2.2 times Rust and
  `record_field_reads` drops from 571 to 233 million instructions.
  Details are in `2026-10-24-batch-7-step-10d-lookups-and-variants.md`.
- In progress: 10c, strings. A `list[str]` records where its elements
  lie once enough reads miss, and a loop compares an element with a
  literal in generated code. With LLVM, `string_list_scan` runs in 33
  million instructions instead of 129 million, 2.5 times Rust. Details
  are in `2026-10-24-batch-7-step-10c-strings.md`.
- In progress: 10e, scalar-key hashing. `dict` and `set` hash a scalar
  or `str` key with one SipHash write, and `int64` keys reach the runtime
  without a box. With LLVM, `set_insert_contains` runs in 59 million
  instructions instead of 135 million, 1.9 times Rust. Details are in
  `2026-10-24-batch-7-step-10e-scalar-keys.md`.
- In progress: 10f, list push fast path. `append` on a list of unboxed
  scalars stores the element in generated code while the list has room.
  With LLVM, `int_list_sum` runs in 16 million instructions instead of 42
  million, 1.2 times Rust. Details are in
  `2026-10-24-batch-7-step-10f-list-push.md`.
- In progress: 10g, lent lookups. A lookup whose found value is only
  matched or read borrows the stored value instead of copying it. With
  LLVM, `record_field_reads` runs in 135 million instructions instead of
  227 million, 3.8 times Rust. Details are in
  `2026-10-24-batch-7-step-10g-lent-lookups.md`.

## Aura 0.6.0 preview release (complete)

- Target: release 0.6.0-preview with Batch 6 and phase 1 of Batch 7. This
  is the release in step 7 of the Batch 7 delivery plan.
- Done: released 2026-10-21 from `main` at `840f91ee` (PR #99) as
  `v0.6.0-preview`. Release `39583781735` published the archives, docs,
  VSIX, and extension 0.6.0. Details are in
  `2026-10-21-v0.6.0-preview-release.md`.
- Measured: four of six programs meet their phase 1 targets on Linux and
  macOS arm64. `record_field_reads` misses on both, and `fib(30)` misses on
  macOS arm64.
- Next: phase 2 of Batch 7, starting with step 8.

## Batch 7 design checkpoint: Rust-class native performance (ratified)

- Target: bring Batch 7's four key decisions to John, as he asked on
  2026-10-19: the native backend, inlining, bounds checks, and SIMD.
- Done: `architecture_docs/22-batch-7-design-checkpoint.md` records where
  native time goes, the options for each decision, a recommended default,
  and a ten-step delivery plan. Notes are in
  `2026-10-20-batch-7-design-checkpoint.md`.
- Verification: documentation checks only. The checkpoint changes no code.
- Ratified: John approved the bounds-check and SIMD recommendations on
  2026-10-20 and chose LLVM as the only native backend. Phase 1 fixes runtime
  costs on Cranelift and ships a release. Phase 2 replaces Cranelift with
  LLVM and removes it. LLVM's inliner replaces the planned MIR inliner.
- Next: step 1, below.

## Batch 7 strings, keys, and membership without boxes (complete)

- Target: remove the per-operation boxes in the string, `dict`, `set`, and
  record programs before step 7, the option recommended to John on
  2026-10-20.
- Done: f-strings build in one string, literal `str` keys and `int64` set
  needles are looked up without a box, a lent loop element skips its second
  bounds check, and a repeated type tag is dropped. Notes are in
  `2026-10-21-batch-7-strings-keys-membership.md`.
- Verification: see the work note. Every program prints the same output.
  `string_list_scan`, `dict_build_get`, and `set_insert_contains` now meet
  their phase 1 targets. `record_field_reads` is about 11x Rust against 8x.
- Done: merged in PR #98.

## Batch 7 unboxed scalar lists (complete)

- Target: store `int64`, `float64`, and `bool` lists unboxed, as John chose
  on 2026-10-20, after step 6 and before step 7.
- Done: `ListElements` keeps `Value`s or unboxed scalars and picks the form
  from the elements. The interpreter and native code read both forms, and
  native code reads scalar forms in place. Notes are in
  `2026-10-20-batch-7-unboxed-scalar-lists.md`.
- Verification: see the work note. `int_list_sum` went from a median of
  21.0 ms to 9.5 ms, about 4.1x Rust. The other collection programs stay
  within 1% of their instruction counts.
- Done: merged in PR #97.

## Batch 7 step 6: integer Array kernels (complete)

- Target: vectorize the `int32` and `int64` Array kernels and keep the
  first-overflow flat index in every diagnostic.
- Done: operators, `wrapping_` and `saturating_` forms, and `sum()` run in
  256-element blocks on machine integers. Notes are in
  `2026-10-20-batch-7-step-6-integer-array-kernels.md`.
- Verification: see the work note. Reference tests compare every kernel
  with an exact element-by-element definition.
- Done: merged in PR #96, with fixes for three advisories published that
  day: RUSTSEC-2026-0381 and RUSTSEC-2026-0382 in the TLS crates, and
  GHSA-698v-4r3x-3vcv in the docs site's vite.

## Batch 7 step 5: proven loop reads and Array reads (complete)

- Target: drop bounds checks the compiler proves in `for` loops, and read
  `Array` scalar elements without boxing.
- Done: `Instruction::IndexInRange` in MIR, checked by the interpreter. A
  loop over a list or a span reads without a bounds check and advances its
  index without an overflow check. Rank-1 `Array` reads by one `int64` are
  inline. Notes are in `2026-10-20-batch-7-step-5-proven-loop-reads.md`.
- Verification: see the work note. `int_list_sum` went from 106,060,271 to
  78,654,607 instructions. An indexed `float64` Array loop went from 367 ms
  to about 10.8 ms.
- Decided: John chose to add a step that stores `int64`, `float64`, and
  `bool` lists unboxed, after step 6 and before step 7.
- Done: merged in PR #95.

## Batch 7 step 4: inline list reads (complete)

- Target: read list lengths and scalar elements inline with one bounds
  check, from a fixed layout the runtime describes.
- Done: a list view in each boxed value, a startup layout check, inline
  `len()` and `int64`, `float64`, and `bool` element reads, and unboxed
  scalar appends. Notes are in `2026-10-20-batch-7-step-4-inline-list-reads.md`.
- Verification: see the work note. `int_list_sum` went from 444,958,513 to
  106,060,271 instructions, and from 47.3 ms to 23.9 ms.
- Done: merged in PR #94.

## Batch 7 step 3: borrowed loop element reads (complete)

- Target: remove per-element copies from shared `for` loops over local lists
  whose body only compares, measures, or searches the element.
- Done: MIR lends each element when `body_only_borrows` accepts the body, a
  pass cancels loan copies consumed by a comparison, and the direct backend
  reads the element in place through five runtime helpers. A loan live
  before a loop now stays active through the loop body, which fixes an
  `AU4001` failure. Notes are in
  `2026-10-20-batch-7-step-3-borrowed-loop-reads.md`.
- Verification: see the work note. `string_list_scan` went from 115.0 ms to
  32.8 ms and `record_field_reads` from 149.9 ms to 122.9 ms.
- Done: merged in PR #93.

## Batch 7 step 2: cheap call frames (complete)

- Target: cut the per-call frame cost on the direct backend without
  changing frame records, the depth limit, or parity.
- Done: one static frame descriptor per function, validated on first call;
  a pointer-sized call stack that keeps its spill allocation; a cached task
  id and task state; returned-view records only for calls that use them.
  Notes are in `2026-10-20-batch-7-step-2-cheap-frames.md`.
- Verification: the workspace tests, the backend parity matrix, clippy,
  fmt, and the native binaries gate pass locally. Callgrind counts for
  `fib(30)` fall from 1,917,708,454 to 568,735,408 instructions.
- Done: merged in PR #92.

## Batch 7 step 1: Rust baselines, build times, and proposed targets (complete)

- Target: Rust counterparts for the five runtime value programs, a
  measurement of `aura build` times, and numeric targets for John to ratify
  before step 2.
- Done: five Rust references in `benchmarks/rust_baselines`, a Rust lane in
  `scripts/bench-runtime-values.py`, and `scripts/bench-compile-time.py`.
  Results and proposed targets are in section E of the checkpoint. Notes are
  in `2026-10-20-batch-7-step-1-baselines.md`.
- Verification: script unit tests and the Rust protocol smoke check pass.
  Measurements ran on a shared Linux container and are diagnostic-grade.
- Done: merged in PR #91. John approved every proposed target on
  2026-10-20.

## Batch 6 step 8: the reference agent, version 2 (complete)

- Target: rewrite the reference tool runner with derived codecs, schemas, and
  a tracing decorator, and add a tutorial chapter and Manual pages. This is
  the last Batch 6 step. John asked on 2026-10-19 for the work to continue
  to Batch 7's key decisions, which come next.
- Done: `examples/agents/tool_runner` is version 2, with a reusable
  `src/agent.au` tool layer. Tutorial chapter 27 and the Typed Tool Agent
  case study teach it. Notes are in
  `2026-10-20-batch-6-step-8-reference-agent.md`.
- Verification: the reference package CLI test on both backends, the
  binary-size bench unit tests, and the documentation example check.
- Done: merged in PR #89. Batch 6 is complete.
- Next: the Batch 7 design checkpoint.

## Batch 6 step 7: generic decorators and the retry rule (complete)

- Target: generic decorators inferred per use, generic decorator factories
  such as `@retry(3)`, and the rule that a retry cannot wrap a function
  with an `own` parameter, on both backends.
- Done: merged in PR #88. Notes are in
  `2026-10-20-batch-6-step-7-generic-decorators.md`.
- Next: step 8.

## Batch 6 step 6: decorators (complete)

- Target: decorator syntax on module-level functions, concrete decorators,
  top-to-bottom evaluation with bottom-to-top application, and recursion
  through the decorated binding, on both backends.
- Done: merged in PR #87. Notes are in
  `2026-10-20-batch-6-step-6-decorators.md`.
- Next: step 7.

## Batch 6 step 5: schema descriptions and the agreement test (complete)

- Target: carry class, enum, and field docstrings into derived schemas as
  `description`, and test that each derived schema accepts exactly what its
  decoder accepts.
- Done: merged in PR #86. Notes are in
  `2026-10-20-batch-6-step-5-schema-descriptions.md`.
- Next: step 6.

## Batch 6 step 4: derived codecs for enums and unions (complete)

- Target: derive `json.Codec` for enums, and accept union fields whose
  members have different JSON kinds, on both backends.
- Done: merged in PR #85. Notes are in
  `2026-10-20-batch-6-step-4-enum-codecs.md`.
- Next: step 5.

## Batch 6 step 3: derived codecs for classes (complete)

- Target: derive `encode`, `decode`, and `schema` from a bodyless
  `impl json.Codec for C` for a class, with field paths in errors, on both
  backends.
- Done: merged in PR #84. Notes are in
  `2026-10-19-batch-6-step-3-derived-codecs.md`.
- Next: step 4.

## Batch 6 step 2: the `json.Codec` trait (complete)

- Target: add the `json.Codec` trait, `json.DecodeError`, and the generic
  `json.encode`, `json.decode`, `json.decode_text`, and `json.schema`
  functions, with explicit implementations, on both backends.
- Done: merged in PR #83 (`3765188`). Notes are in
  `2026-10-19-batch-6-step-2-json-codec.md`.
- Next: step 3.

## Batch 6 step 1: associated methods through a type parameter (complete)

- Target: let a generic function call a trait's associated method through
  its bounded type parameter, such as `T.parse(text)`, on both backends.
- Done: merged in PR #82 (`f43d99a`). Notes are in
  `2026-10-19-batch-6-step-1-associated-type-param-calls.md`.
- Next: step 2.

## Batch 6 design checkpoint (complete)

- Target: plan Batch 6, typed JSON codecs with schemas and decorators, as a
  design checkpoint John can ratify.
- Done: `architecture_docs/21-batch-6-design-checkpoint.md` merged in PR #81.
  John approved all seven recommended defaults on 2026-10-19. Notes are in
  `2026-10-19-batch-6-design-checkpoint.md`.
- Verification: documentation only.
- Next: step 1, associated-method calls through a bounded type parameter.

## Aura 0.5.0 preview release (complete)

- Target: release 0.5.0-preview with Batch 5, Batch 7a, and the bug hunt
  fixes. John chose to release before Batch 6 on 2026-10-19.
- Done: PR #79 merged as `b18cd46e`. The `v0.5.0-preview` tag was pushed
  after John approved, and Release `39282559004` published the archives,
  docs, VSIX, and extension 0.5.0. Details are in
  `2026-10-19-v0.5.0-preview-release.md`.
- Next: the Batch 6 design checkpoint.

## Bug hunt before 0.5.0-preview (complete)

- Target: find and fix bugs in the work merged since v0.4.1-preview before
  the 0.5.0-preview release. John chose "Fix all" on 2026-10-19, so every
  confirmed bug gets a regression test and a fix first.
- Done: two direct-backend field-lending regressions from PR #60 and
  eleven older bugs, merged in PR #78. They cover nested index writes,
  resource duplication through `get` and `copy`, loan release, union Copy
  parameters, `match mut` over views, element `sort`, lambdas that name
  modules, module constants, default argument scope, and private class
  names in unions. Details are in `2026-10-19-pre-0.5.0-bug-hunt.md`.
- Verification: hosted CI passed on Linux and macOS for PR #78.

## Batch 7a: runtime value performance (complete)

- Target: implement the runtime half of roadmap Batch 7a, hash-indexed
  `dict` and `set` and the value representation, as planned in the
  [Batch 7a design checkpoint](../architecture_docs/20-batch-7a-design-checkpoint.md).
  John approved starting on 2026-10-17. `fs.rename`, file sync, and the
  shared-binding resource-method checker fix ship from a separate thread.
- Done: hash-indexed `dict` and `set` (PR #66), interned type tags
  (PR #67), borrowed reads (PR #68), list loops without per-element
  `Lookup` values and linear owned loops (PR #69), a hashed ownership
  ledger with measurements (PR #70), unboxed `int64`, `float64`, and
  `bool` list reads (PR #71), unboxed comparisons (PR #72),
  copy-on-write `dict` and `set` storage (PR #73), and copy-on-write
  `list` storage (PR #74), and lock-free values confined to one
  thread (PR #76).
  `dict_build_get` went from 18.47 s to 0.31 s, `int_list_sum` from
  1.96 s to 0.048 s, and `string_list_scan` from 1.60 s to 0.11 s. AuraDB
  `update` by id went from 7,895 µs to 20 µs per operation.
- Verification: each PR passed hosted CI on Linux and macOS. The
  Performance chapter records the runs.
- Follow-up: a value shared between task threads still takes its lock on
  every access. Type tagging and the ownership ledger dominate
  `record_field_reads`.

## AuraDB benchmark fixes (complete)

- Target: fix the defects John's AuraDB benchmark exposed and put the
  remaining runtime work on the roadmap. John approved this on 2026-10-16.
- Done: dependency packages can call builtin modules. The direct backend
  lends collection fields, field arguments, and `lookup` entries instead of
  deep-cloning them. AuraDB `get` by id went from 16,240 to 35 µs/op at
  n=1,000. John moved Batch 7's runtime work ahead of Batch 6 as Batch 7a,
  which owns hash-indexed `dict` and `set`, the value representation, and
  `fs.rename`.
  Details are in `2026-10-16-auradb-benchmark-fixes.md`.
- Merged as PR #60. The forced MIR and direct parity matrix then caught a
  regression: a collection method on a field of a narrowed `X | None`
  local failed with `AU4001`. The follow-up PR fixes it with a regression
  test.

## Batch 5: lean native binaries (complete)

- Target: implement the ratified
  [Batch 5 design checkpoint](../architecture_docs/19-batch-5-design-checkpoint.md).
  John approved all four recommendations on 2026-10-16.
- Done: steps 0, 1, 2a, 2b, 2c, 4, and 5 merged in PRs #55, #57, #58, #59,
  #62, and #63. Step 3 was dropped on 2026-10-16 after it measured at about
  10 KB of drop glue. Step 6 records the final measurements, the
  Performance chapter table, the roadmap row, and this entry.
- Result on Linux x86-64: hello world went from 5,057,904 to 927,888 bytes
  and the reference agent from 5,384,768 to 1,520,368. User programs link
  `libaura_runtime.a`, 61,530,080 bytes, in place of the 132,235,406-byte
  compiler archive. On macOS arm64, hello world is 922,344 bytes and the
  agent 1,446,128.
- Hello world contains no compiler, TOML, HTTP, URL, or JSON code. About
  11 KB of `rustls`, `ring`, and `tungstenite` drop glue remains, reached
  through the runtime value type.
- Verification: the `native-binaries` CI job enforces the absence,
  presence, and 10% size gates on both platforms. Step 6 moves the macOS
  baselines to the step 5 sizes. See `2026-10-17-batch-5-step-6.md`.
- The open item on resource methods through a shared match binding was
  decided on 2026-10-17 and moved to Batch 7a below.

## Aura 0.4.1 preview release (complete)

- Released 2026-10-16 from `main` at `1665d4d2` (PR #53) as
  `v0.4.1-preview`: CLI, compiler, language server, and VS Code extension
  0.4.1. It ships the fixes from PR #52.
- Hosted CI `38867459789` passed on PR #53 on both platforms. The
  annotated, unsigned tag on `1665d4d2` ran Release `38884366924`, which
  published the GitHub Release with three CLI archives, the docs archive,
  and the VSIX, and published extension 0.4.1 to the Visual Studio
  Marketplace and Open VSX. Details are in
  `2026-10-16-v0.4.1-preview-release.md`.
- `VSCE_PAT` must be an org-scoped token before 2026-12-01.

## Aura 0.4.1 fixes (complete)

- Target: fix the defects left open after Batch 4 and remove the shared git
  cache fallback from the 0.4.0 security review.
- Done: casts of call results, duplicate class patterns in an or-pattern
  over a union, module-alias unions on the MIR backend, enum payload arity
  in the MIR validator, and the git cache fallback, each with a regression
  test. Three reported defects no longer reproduce and gained regression
  tests. Details are in `2026-10-15-v0.4.1-fixes.md`.
- Merged as PR #52 (`cb7e3472`) after hosted CI `38832731601` passed on
  Linux and macOS.

## 0.4.0 preview security review (complete)

- Target: security review of the `v0.4.0-preview` candidate, as John asked,
  and fixes for confirmed issues.
- Done: language server no longer runs workspace binaries by default,
  pinned publish tools with step-scoped tokens, installer truncation guard,
  read-only CI token, strict HTTP length parsing. Details are in
  `2026-10-15-v0.4.0-security-review.md`.
- Merged as PR #49 (`f8257c8`) after green hosted CI.

## Aura 0.4.0 preview release (complete)

- Released 2026-10-15 from `main` at `cbb654e4` (PR #50) as
  `v0.4.0-preview`: CLI, compiler, language server, and VS Code extension
  0.4.0. It ships Batches 2, 3, and 4. Release preparation merged as PR #48
  (`53382d17`). An external review of that commit found 11 defects, so its
  tag was held and never pushed. PR #50 fixes all 11 with regression tests,
  plus element views of returned views, the docs deploy gate, and stale 0.3
  labels. The security fixes from PR #49 are included.
- Hosted CI `38741730088` passed on PR #50 on both platforms. Main CI
  `38759172723` and Docs `38759173104` are green on the merge commit. The
  annotated, unsigned tag on `cbb654e4` ran Release `38762272903`, which
  published the GitHub Release with three CLI archives, the docs archive,
  and the VSIX, and published extension 0.4.0 to the Visual Studio
  Marketplace and Open VSX. Details are in
  `2026-10-14-v0.4.0-preview-release.md`,
  `2026-10-15-v0.4.0-review-fixes.md`, and
  `2026-10-15-v0.4.0-security-review.md`.
- `VSCE_PAT` must be an org-scoped token before 2026-12-01.

## Batch 4: everyday syntax and API usability (complete)

- Target: implement the ratified
  [Batch 4 design checkpoint](../architecture_docs/18-batch-4-design-checkpoint.md)
  and leave `main` ready for a release. No version bump or tag in this work.
- Done, each merged after a green hosted run:
  - trailing commas and parenthesized imports (PR #33);
  - the syntax-reflowing `aura fmt`, `aura fmt --stdin`, and LSP
    formatting (PR #34);
  - text and byte conveniences (PR #36);
  - the prelude `Display` trait and read-only `@property` getters
    (PR #38);
  - tuple rest elements, list sequence patterns, and keyword class
    patterns (PR #39);
  - docstrings, editor documentation, and `aura doc` (PR #40);
  - two ownership fixes found during the work (PR #41).
- Diagnostics `AU2040` through `AU2045` cover the new rules. ADR-0055,
  ADR-0056, and ADR-0063 record the implementation.
- Known defects left for follow-up are listed in
  `2026-10-12-batch-4-completion.md`.
- Details per family are in the `2026-10-11-batch-4-*.md` notes.

## Batch 3 phase 3a (initialization; complete)

- Target: `__init__(self, ...)`, field defaults before the body, definite
  initialization, initializer visibility, named fallible factories, and
  partial-construction cleanup, per checkpoint section E (Q12-Q16 A) and
  ADR-0059. Branch `claude/batch-3-5eibyq`; work note
  `2026-10-11-batch-3-phase-3a.md`.
- Done: checker (`AU2016`, `AU3012`, `AU2005`, `AU3004`, private
  initializer `AU2001`), MIR lowering to a receiver-less `C.__init__` with
  an absent-field object slot, the shared slot validator with forged-MIR
  refusals, both backends, editor signature help, hover, and completion,
  semantic interface 18, manual, tutorial chapter 5, and two examples.
  The slot representation replaces G1's `DropInitialized` action; the
  deviation is recorded in ADR-0059.
- Verification: merged in PR #35 after a green hosted run, including the
  coverage floors.

## Batch 3 phase 3b (context managers; complete)

- Target: typed and generic `with` managers, multiple header items, and
  cleanup under cancellation, per checkpoint section F (Q17-Q22 A) and
  ADR-0060. Work note `2026-10-11-batch-3-phase-3b.md`.
- Done: `__enter__`/`__exit__` managers and `close`-only managers, generic
  managers, multi-item headers, entry views, `Result` exits, typed MIR
  cleanup actions with validator refusals, both backends, editor hover,
  docs, and `examples/resources/context_managers.au`. `AU2017` joins the
  registry. Semantic interface 19.
- Verification: merged in PR #45 after a green hosted run, including the
  coverage floors and full forced backend parity.

## Batch 2 completion: union borrowing and phase 2b (complete)

- Target: borrowing non-copy values into union parameters (`AU2010`),
  then phase 2b (slice views and `Span[T]`, returned range views, and the
  dictionary lookup review), each merged after one green hosted run. No
  version bump or release in this work.
- Union borrowing merged as PR #37 (`68b6080`). A bare union parameter
  borrows a member place for the call with no copy, and a `match`
  expression argument no longer moves its local.
- Phase 2b merged as PR #42 (`40ff76e`): `Span[T]` slice views, returned
  range views, the dictionary lookup review, span validator tests, editor
  hover and completion, and documentation. Hosted verify passed on Ubuntu
  and macOS at `541af66`, including the compiler coverage floors.
- Details are in `2026-10-11-batch-2-completion.md`.

## Aura 0.3.6 preview release (complete)

- Released 2026-10-11 from `main` at `5652e469` (PR #31) as
  `v0.3.6-preview`: CLI, compiler, and language server 0.3.6, VS Code
  extension 0.3.7. It fixes the five defects from the external 0.3.5
  preview review plus a wide integer literal argument to a view-returning
  call, each with a forced MIR/direct parity fixture. Hosted CI
  `38135258181` passed on PR #31, and main CI `38141466384` and Docs
  `38141466382` are green; the tag push ran Release `38153692915`, which
  published the GitHub Release and the extension. Details are in
  `2026-10-11-v0.3.5-review-fixes.md` and
  `2026-10-11-v0.3.6-preview-release.md`.
- Next: borrowing non-copy values into union parameters (`AU2010`), then
  phase 2b (slice views and `Span[T]`).

## Aura 0.3.5 preview release (complete)

- Released 2026-10-11 from `main` at `420ddbef` (PR #29) as
  `v0.3.5-preview`: CLI, compiler, and language server 0.3.5, VS Code
  extension 0.3.6. Hosted CI `38093579653` and Docs `38093579652` green on
  both platforms; the tag push ran Release `38125107495`, which published
  the GitHub Release and the extension to the Visual Studio Marketplace and
  Open VSX. Details are in `2026-10-10-v0.3.5-preview-release.md`.
- Next: borrowing non-copy values into union parameters (`AU2010`), then
  phase 2b (slice views and `Span[T]`).

## Aura 0.3.4 preview release (complete)

- Released 2026-09-22 from `main` at `0d517519` as `v0.3.4-preview`, with
  every user-facing document rewritten in the AGENTS.md style and the
  documentation tests removed. Local chain green at `3da266fc` (96.47 /
  97.41 / 95.30); hosted CI `35764567940` green on both platforms. Details
  are in `2026-09-22-v0.3.4-preview-release.md`.
- Next: the documentation example check (`docs/example-check`), script
  bindings after the first statement (`lang/script-bindings`), then phase 2a
  item 1.

## Batch 2 phase 2a (element and entry loans; complete)

- Complete on 2026-09-24. Step 1 shipped in 0.3.4 (PR #17); PRs #20
  through #27 landed script bindings and narrowing, contextual element
  reads, `AU3011`, owned bindings, `lookup`, mutable iteration
  write-through, returned element views, and the audited receiver table.
  The closeout pull request adds the returned-element forged-MIR test and
  the completion record. Details are in `2026-09-21-batch-2-phase-2a.md`
  and ADR-0061.
- Next: borrowing non-copy values into union parameters (`AU2010`) as its
  own design item, then phase 2b (slice views and returned collection
  views).

## Batch 1 representation phase (complete) and Batch 2–3 design checkpoint (ratified)

- Representation phase: branch `codex/batch-1-representation` from
  `2339f9f4`; work note `2026-09-20-batch-1-representation.md`. First pull
  request: runtime allocation counters (`AURA_RUNTIME_STATS=1`), the
  `benchmarks/representation` lane, and inline unions on the direct backend
  for unions whose members are all scalars, `None`, or plain classes
  (Q9 A). Second pull request: unions with runtime-object members inline
  as owned handle words (branch `codex/batch-1-representation-2`). Third:
  the four-word callable layout (Q15 A / Q16 A) with the measured table
  re-recorded (branch `codex/batch-1-representation-3`: a descriptor word
  naming the shape plus three environment words, overflow in one checked
  block, boxing only at boundaries; the boxed indirect-call path is
  removed). Third pull request verification: complete local chain green
  at `cc44f661` on 2026-09-21 (coverage 96.4769 / 97.3806 / 95.2933 against
  the unchanged floors, a line margin of about 21 lines); hosted:
  [PR #16](https://github.com/johnolafenwa/Aura/pull/16) merged `5cf6655e`
  as `c308f9ba` after branch CI `35606036720` passed on both platforms on
  its first attempt (Docs `35606036719`); main CI `35621435983` and Docs
  `35621435975` are green. Hosted coverage totals are in the work-note
  evidence table (about 96.48 / 97.38 / 95.29 on both platforms). The
  representation phase is complete. First pull request verification: complete local chain green
  at `ee8f1d74` on 2026-09-20 (coverage 96.4690 / 97.3506 / 95.2864 against
  floors 96.46 / 97.33 / 95.23, unchanged); hosted:
  [PR #14](https://github.com/johnolafenwa/Aura/pull/14) merged `5578afee`
  as `4c029a8c` after branch CI `35531010620` passed on both platforms
  (macOS on its second attempt after the native-cache contention flake;
  Docs `35531010740`); main CI `35543350414` and Docs `35543350437` are
  green. Hosted coverage totals are in the work-note evidence table
  (about 96.47 / 97.35 / 95.29 on both platforms, a line margin of about
  12 lines). Second pull request verification: complete local chain green
  at `16da1096` on 2026-09-21 (coverage 96.4777 / 97.3826 / 95.2840 against
  the unchanged floors, a line margin of about 21 lines after two dead arms
  were removed and the owned-handle paths gained unit tests); hosted:
  [PR #15](https://github.com/johnolafenwa/Aura/pull/15) merged `e09dbcb5`
  as `150f64cc` after branch CI `35558636280` passed on both platforms
  (Docs `35558636292`); main CI `35566991383` and Docs `35566991384` are green.
  Hosted coverage totals are in the work-note evidence table (about
  96.48 / 97.38 / 95.28 on both platforms, a line margin of about 20
  lines).
- Batch 2–3 checkpoint: `architecture_docs/17-batch-2-3-design-checkpoint.md`
  drafted and ratified 2026-09-20 under the owner's delegated instruction
  (Pythonic without breaking safety or performance); all 28 questions A.
  Implementation (2a element/entry loans, 2b slice views, 3a initialization
  and exit actions, 3b context managers) begins now that the representation
  phase has merged, starting with the ADR-0059/0060/0061 reconciliation
  stage.

## Batch 1 phase 2 (H2, Option removal; complete)

- Target: remove the language builtin `Option[T]`, `Option.Some/None`, the
  contextual short constructors, and the `T?` suffix across the maintained
  surface; `T | None` is the sole optional spelling; add `Lookup[T]` and
  `Poll[T]` (Q23 A) and convert every D3 row. Branch `codex/batch-1-phase-2`
  from `b79f9497`; work note `2026-09-19-batch-1-phase-2.md`.
- State: compiler, both runtimes and backends, analysis, language server,
  extension grammar, fixtures (61 converted, 8 `T?` conversions, the H2
  families and coverage companions added), unit/integration/CLI tests,
  benchmarks, manual, tutorials (344 fences pass), examples (reference tool
  runner output byte-identical), and records converted. Two checker holes
  found by the phase are fixed and pinned: a callable bound into a
  `(def(...)) | None` destination now meets the bare-destination contract
  rule (`AU2015`) at the checker, and reading a bound's method as a member of
  a type-parameter value is refused (`AU2005`) instead of trapping at
  runtime. The unit value renders as `None` (an absent optional printed
  empty text after the removal).
- Verification: the complete local `npm run ci` chain is green at `d00b232a`
  on 2026-09-20. Compiler coverage 96.4984% lines / 97.4197% functions /
  95.3211% regions against floors 96.46 / 97.33 / 95.23 (floors unchanged);
  LSP 116/116 tests at 100% coverage; extension 28/28 tests and packaging;
  forced backend parity, CLI, reference, tutorial, docs, audit, clippy, and
  hygiene gates pass.
- Hosted integration: [PR #13](https://github.com/johnolafenwa/Aura/pull/13) merged `e7ce8ddf` as `ae106162` after
  branch CI `35495364398` passed on Ubuntu 24.04 and macOS 15 (Docs
  `35495364406`, Tutorial Examples `35495364397`); main CI `35501298799` is
  green on both platforms (Docs `35501298793`, Tutorial Examples
  `35501298806`). Hosted coverage totals are in the work-note evidence
  table (about 96.50 / 97.42 / 95.32 on both platforms).
- Next: the representation phase (Q9/Q15/Q16 A layout with allocation
  measurements; no FFI/ABI claim and no 0.4 before it).

## Held-finding closeout (complete)

- Target: exact bare callable contracts and explicit adapters (finding 10),
  compiler-owned signature help/references/rename (finding 12-LSP), and the
  post-H2 representation ruling (finding 11). H2 is excluded.
- Branch: `codex/batch-1-phase-1-closeout`, based on `226c1850`.
- Implemented: checker/MIR adapter distinction, callable source migrations,
  compiler editor queries and CLI/LSP bridges, and the ratification/docs updates.
- Coverage companions (2026-09-19): the eleven existing forged-MIR tests that
  now reject at contract authentication (nine merge, two stored-task) each
  gained a companion that carries the forgery past authentication and fails
  on the former downstream path, plus two consistent-forgery binder cases and
  eleven `CallableAdapt` validator forgeries; every companion pins the same
  shared reason at `run_mir` and `emit_host_native_object`.
- Dependency: `rustls` 0.23.45 (with `rustls-webpki` and `aws-lc-sys`) for
  RUSTSEC-2026-0285, published 2026-09-14; the audit gate fails on any older
  lockfile, including `main` as merged on 2026-09-13.
- Verification: the complete local `npm run ci` chain is green at `a60e93ca`
  on 2026-09-19. Compiler coverage 96.4906% lines / 97.3606% functions / 95.3133%
  regions against floors 96.46 / 97.33 / 95.23 (floors unchanged); LSP
  116/116 tests at 100% coverage; extension 28/28 tests and packaging; forced
  backend parity, CLI, reference, tutorial, docs, audit, clippy, and hygiene
  gates pass.
- Hosted integration: [PR #12](https://github.com/johnolafenwa/Aura/pull/12) merged `59cdd7cc` as `185e0d71` after
  branch CI `35449305648` passed on Ubuntu 24.04 and macOS 15 (Docs
  `35449305652`, Tutorial Examples `35449305679`); main CI `35456045453`
  is green on both platforms (Docs `35456045495`, Tutorial Examples
  `35456045487`). Hosted coverage totals are in the work-note
  closeout table.
- Next: H2 (Option removal), then the representation phase.

## Batch 1 phase 1 (complete; review fixes and closeout merged)

- Target: implement the ratified foundations and owned callables, complete
  extraction and feature commits in the prescribed order, and merge after
  green branch and main CI. Branch: `codex/batch-1-phase-1`, from `7685199`.
- Stage 1: ADR answer records and dated dependent amendments pass 14-document
  scope/link checks and all 15 identity tests; committed as `b05ddda`.
- Pre-extraction baseline: nine fixture suites, two semantic characterizations,
  378 CLI tests, and native-codegen acceptance pass. E2.1 repeats those gates
  successfully, plus all 1,885 compiler unit tests; all fixture hashes remain
  unchanged. E2.1 commit: `83ee945`. E2.2 places/loans repeats all required
  gates successfully, with 404 semantic unit tests, committed as `38c995c`.
  E2.3 passes complete compiler/fixture/CLI/native acceptance and all 385
  forced parity cases. Coverage is 96.314750% lines / 97.221029% functions /
  94.821287% regions, above unchanged floors. E2.3 commit: `e600cb4`.
- Parser family is complete: ten positive/fourteen negative fixtures added
  failing first; seven AST tests, 84 parser tests, full fixtures, 385 forced
  parity cases, 378 CLI tests, and native acceptance pass. The two changed JSON
  assertions pass after pinning new metadata. Schema 7 and all 96 bridge tests
  are green. The normalization/alias family passes all nine fixture suites,
  378 CLI tests, native acceptance, and 400 forced parity cases. It adds 49
  top-level fixtures plus type/alias and bounded metadata regressions. Schema 8
  rejection/current-schema tests pass; all 111 LSP tests retain 100% coverage.
- Normalization/aliases committed as `7ad4089`. Injection verification is complete:
  transactional member selection, shared typed MIR injection, and metadata
  validation are implemented. All 24 new run-pass fixtures match both forced
  backends; 11 new check-fail fixtures pin diagnostics. Final gates pass all
  nine fixture suites, 378 CLI tests, native acceptance, and 424 forced parity
  cases. Borrowed storage and named/method/indirect call-layout regressions
  are closed. Clippy and formatting pass; frozen source hashes are unchanged.
- Injection committed as `3f9f95a`. Type patterns/exhaustiveness is complete
  (committed as `9ab3176b`, semantic interface schema 9):
  the checker pattern module is extracted; 51 focused pattern cases and
  167 common MIR security regressions pass after the container callable
  identity closure and the independent review's ten findings (see the work
  note's 2026-09-10 sections). Structural payload views cover
  nested enums, imported generic types, and the retained Option library. The
  shared public/deserialized MIR validator now enforces payload proofs and
  layout, mutation/move/cleanup authority, payload-return containment, and
  nominal metadata uniqueness before both runtimes. Post-fix verification
  passes all 1,906 compiler unit tests, all nine fixture suites, 34 CLI unit
  tests, all 378 CLI product tests and their integration packages, and
  warning-denied workspace Clippy. The final audit's runtime-selected
  container bypass, a return-path laundering gap, and forged call-result and
  parameter metadata are closed with dual-backend regressions; regressions the
  uncommitted work introduced in ordinary programs are repaired. Indirect
  calls and task starts are now fail-closed on missing callable identity, with
  closure, `items`, and `copy` identities recorded and a latent over-strict
  consuming-call rule removed. Daybreak Blue was unavailable and its absence is
  recorded rather than substituted. An accidental checkout of the validator was
  recovered from the rollout logs and verified against twelve recorded hashes.
  The final-file unit, integration, CLI, and forced parity reruns pass; the
  coverage floor check measures 95.29/96.10/94.03 against unchanged floors of
  96.30/97.21/94.71, so a coverage-recovery change follows the family commit
  before the narrowing family. The family is committed as `9ab3176`; the
  recovery change (about 110 forged-MIR, checker, analysis, and runtime cases,
  eight unit tests, 30 dual-backend fixtures, two validator corrections, and
  a `match mut` view-lock fix) raises coverage to 95.85/96.76/94.45 and is
  committed with the remaining floor gap carried to the phase-end ratchet.
- Narrowing and flow family (2026-09-10): `is None` / `is not None` refine
  stable places (locals, parameters, fixed fields, tuple positions, views)
  through `not`/`and`/`or`, `if`/`elif`/`while`, conditional expressions,
  and diverging `return`/`break`/`continue` edges; joins keep facts on every
  reachable path; assignment, `match mut`, and mutable call access end a fact
  and a stale member use reports AU2014 with test and invalidation spans.
  Single-member facts change the effective type through a span-keyed
  `NarrowedRead` side table shared by the lowering and the analysis hover;
  multi-member facts sharpen match coverage. Every `is None` leaf lowers to a
  validator-proven tag-test branch on both backends. Probing found and fixed
  two defects beyond the plan: the value form `flag = value is None` lowered
  as a constant, and returning a narrowed Copy member of a shared parameter
  was rejected as a borrowed move. Thirteen run-pass, eight check-fail, and
  one parse-fail fixtures; Manual, tutorial 09, example, grammar, and the
  AU2010–AU2015 registry rows are updated.
- Generic members family (2026-09-10): type parameters are union members
  end to end. The checker infers a parameter from the remainder of a union
  argument (AU2010 when nothing or more than one parameter could take it),
  re-types arguments under the resolved union, and keeps `case V` at AU2013.
  Both backends share a structural union identity: values built in generic
  bodies keep their symbolic layout and every union operation aligns them by
  the active member, flattening union-typed `V` payloads, so
  `present[int64 | None](None)` and `absent[int64 | None]()` agree. A
  `NoneTest` rvalue decides `is None` on bare type-parameter values at run
  time; the validator accepts specialized union arguments; the semantic
  interface schema is 10. Four run-pass and three check-fail fixtures, the
  generics chapter, and the backend-boundary note are updated.
- Union properties family (2026-09-10): union equality is active-member
  equality shared by both backends and by dictionary and set keys, with
  member operands injected for the comparison only (AU2003 for nonmembers or
  different unions, AU2011 for ambiguous literals); Copy, clone, and
  Transfer derive from every member; trait methods dispatch on the active
  member when every member shares one contract, including mutable and
  consuming receivers on both backends; ordering and arithmetic on unions
  are AU2003. Four run-pass and six check-fail fixtures plus Manual updates.
- Layout, interfaces, and drop plans family (2026-09-10): every union a
  module uses carries one encoded explicit-tag plan (dense canonical tags,
  smallest tag width, widest member alignment and size, rounded total, per-
  member Copy and drop obligations) that the shared validator recomputes and
  both backends ingest; unplanned, forged, stale, or duplicate plans fail
  closed; schema 11. Runtime values stay tagged boxed values on both paths,
  so the plan is the shared ABI contract rather than a second representation.
- Nullable handle FFI results family (2026-09-11): exactly a declared opaque
  handle plus `None` as an extern result is marshalled as one nullable C
  pointer on both backends (null is `None`, non-null the owned handle, byte
  writeback first); every other extern union is AU2010; the direct call spec
  is version 1; and the direct FFI helper now reports engine failures as
  AU4005 instead of aborting while unwinding through generated code.
- Callable contracts family (2026-09-11): callable types, declarations, and
  lambdas carry complete contracts (names, one `*` keyword-only boundary,
  `= ...` default promises); a written destination admits only safe
  restrictions, inference never invents a common contract (AU2015),
  keyword-only binding is enforced (AU2004), a thin alias call adapts a
  function value explicitly, trait conformance compares the boundary, and the
  validator checks admission at every callable boundary; schema 12.
- Callable packing and call kinds family (2026-09-11): `Callable[...]` and
  `TaskCallable[...]` owned storage types with explicit alias-call packing,
  contract admission, kind weakening only, loan captures refused, Transfer
  proof for task callables, owned-capture mutation making closures Mutable
  with environment writeback on both backends, calls through fields and
  elements, and erased identities validated at every boundary; schema 13.
- TaskCallable targets family (2026-09-11): every `TaskGroup` start method
  takes a stored `TaskCallable` target by move on both backends, Mutable
  targets own their captures in the child, ordinary erased callables are
  refused by checker and validator, and function-valued task results keep
  their callable type.
- Bound methods family (2026-09-11): `receiver.method` is a synthesized
  closure over the receiver with the method's contract and a call kind from
  the receiver capability (Copy snapshot, owned move, borrowed receivers
  refused), `Class.method` is a thin function value, and omitted defaults
  bind through the method's own helpers on both backends.
- Bound methods family committed (`7a760ad4`); the generic type-argument
  follow-up (`method[T]` and expected-contract inference) is gated separately.
- Generic bound-method follow-up committed (`3108f3cd`).
- Stored argument-origin views family (2026-09-11): a stored callable's
  result may be `view [mut] T from name` for one named parameter; values,
  packing, and calls through locals, fields, and container elements work on
  both backends; owned and view contracts never admit each other; `from
  self` origins and task callables are refused; schema 14.
- Stored-view family committed (`a39bb312`).
- Shared callback sites family (2026-09-11): list algorithms, `Array.map`,
  and `control.retry` borrow packed Shared callable values with ABI-equal,
  positionally callable contracts; Mutable/Consuming packed values and
  keyword-only element parameters are refused.
- Callback-sites family committed (`13824c3c`) with the interpreter
  root-task stack fix and the task stack headroom diagnostic.
- Reference agent version 1 installed (144 lines, pinned stdout on both
  backends); extension grammar tokenizes stored view contracts; LSP coverage
  at 100%.
- Reference agent and editor updates committed (`7065aa65`). Maintained
  documentation pass complete: generics and ownership pages cross-link bound
  methods and stored view contracts, the unreleased changelog records the
  phase, LLM export regenerated; reference, tutorial, and hygiene gates green.
- Full local verification and ratchet complete: the coverage-only FFI test
  was repaired (spec version 1), 350 coverage tests and three run-pass
  fixtures were added, four lowering/estimator defects and a dead identity
  spelling were fixed, and the complete `npm run ci` chain is green. Coverage
  measured 96.4664% lines / 97.3304% functions / 95.2373% regions; floors
  raised to 96.46 / 97.33 / 95.23. LSP coverage 100%.
- [PR #9](https://github.com/johnolafenwa/Aura/pull/9) merged final head
  `110a35b8` as `1b130a03` after branch CI `34676571772` passed on Ubuntu
  24.04 and macOS 15 with Tutorial Examples `34676571746` and Docs
  `34676571773`; hosted coverage 96.46/96.47% lines, 97.33% functions,
  95.24% regions above the raised floors. Main CI `34681069434` passed on
  macOS; its Ubuntu job was cancelled twice at the 120-minute job limit with
  no gate failure. [PR #10](https://github.com/johnolafenwa/Aura/pull/10)
  raised the limit to 180 minutes and merged as `d38381c4`; main CI
  `34698888164` is green on both platforms. Tutorial Examples `34681069450`
  and Docs `34681069559` passed at the phase merge commit.
- Independent review (2026-09-13, `work/2026-09-13-batch-1-phase-1-review.md`):
  one blocker (a stored `TaskCallable` target skipped Transfer on omitted
  defaults and keyword-bound slots), 22 should-fix findings, 3 notes; verdict
  "do not start H2 yet". The review fixes are merged through
  [PR #11](https://github.com/johnolafenwa/Aura/pull/11) as `998423ef`:
  blocker and findings 1–9, 12 (analysis), 13–26 fixed with checker fixtures,
  forced MIR/direct parity, and tests at both validator boundaries. Complete
  local CI passed at `93167a28`: compiler coverage 96.4738% lines /
  97.3631% functions / 95.2973% regions; LSP coverage 100%. Findings 10
  (implicit contract restriction), 11 (boxed union/closure storage), and the
  LSP protocol half of 12 are held for ratification.
- Review-fix integration complete: branch CI `34729810146` passed both
  platforms at `a3020bf9`; main CI `34733744800` passed both platforms at
  `998423ef`. Main macOS needed one job rerun after a shared runtime archive
  was missing during test linking; the rerun passed without source changes.
  Main Docs `34733744793` and Tutorial Examples `34733744802` passed.
  Hosted coverage totals and remaining harness/validator follow-ups are in
  the work-note evidence table.
- Rulings (2026-09-13): finding 10 implement the ratified C5 explicit-adapter
  rule (`AU2015` on differing bare assignment); finding 11 accept the boxed
  union/closure representation as a disclosed interim and schedule the
  ratified layout as its own phase after H2 (gate: no ABI claim or 0.4
  release before it); finding 12-LSP implement signature help, rename, and
  references. Details in the work note "Rulings on the held findings".
- Closeout merged: [PR #12](https://github.com/johnolafenwa/Aura/pull/12) as `185e0d71` (finding 10 + LSP protocol
  handlers + checkpoint/roadmap record of the rulings); main CI `35456045453`
  green on both platforms. Next: H2 (Option removal), then the representation
  phase.
- Option removal and all phase 2 signature changes remain excluded; protected
  user files remain unchanged, and the coverage floors were raised to
  96.46 / 97.33 / 95.23 in the phase-end ratchet.
- Work and handoff ledger: [2026-09-09-batch-1-phase-1.md](2026-09-09-batch-1-phase-1.md).

## Batch 1 design checkpoint (ratified; phase 1 complete)

- Authorized target: the detailed design and ratification, roadmap/index links, a work
  note and this board entry; no compiler, runtime, example, Manual or ADR-body changes.
- Deliverable: [Batch 1 design checkpoint](../architecture_docs/16-batch-1-design-checkpoint.md),
  with 24 recorded ratification answers, all 39 public Option APIs audited, owned
  callable storage costs, a complete hypothetical reference-agent rewrite,
  the sema extraction plan and two implementation phases.
- The ten Approved Decisions and deferred stored-loan boundary remain intact.
  Protected user files are outside the change.
- User ratification: all recommended except Q6 B and Q20 B. Q6 admits
  symmetric union/member equality with a matching payload hash law; Q20 adds
  no wrapper helper. Q23 A retains Lookup/Poll and requires the Batch 2
  element-loan design to revisit an app-facing `V | None` form of `dict.get`.
- Ratification verification passed: six scoped documents, 150 links/anchors,
  all 24 recorded answers, all 15 identity tests, and Manual/tutorial gate-scope
  checks. Original questionnaire options and the ten Approved Decisions are unchanged.
- Ratification recording is complete. ADR amendments and phase 1 implementation
  now proceed under the active Batch 1 phase 1 entry above.
- Work note: [2026-09-08-batch-1-design-checkpoint.md](2026-09-08-batch-1-design-checkpoint.md).

## Pre-Batch-1 foundations items 6 and 7 (complete)

- Authorized target: reference agent version 0, profiling support and attribution,
  Array kernel optimization with bit-identity evidence, task-stack reuse design,
  benchmark-input gate, publication and green branch/main CI. No release or tag.
- Branch `codex/pre-batch-1-items-6-7` starts at `a368dce`. Reference agent v0
  is `fc0361b` (131 Aura lines), with pinned MIR/direct output. The 15-input
  benchmark gate and cache-keyed profiling-symbol option pass their regressions.
- Coverage floors remain 96.30/97.21/94.71. Protected user files stay untouched.
- Attribution complete; the optional frame-storage patch improved 11.10% and was
  reverted below the 20% gate. Shared float kernels vectorize and both runtimes
  match 1,008 pre-change corpus cases in debug/release. Task-stack reuse is scoped.
- All local gates pass; compiler coverage is 96.310927% lines / 97.220630%
  functions / 94.819857% regions, LSP 100%. Contractual clean-detached Array
  addition improves 79.96% to 1.0065x Rust; sum remains within 1.34x Rust.
- Final-head release size verification and publication gates pass. PR #8 merged
  as `52a7ae2` after green Ubuntu/macOS CI `34147227517` and Docs.
- Main CI `34154181644` passed on Ubuntu/macOS; Docs `34154181549` deployed.
  Main macOS coverage is 96.309028% lines / 97.220630% functions / 94.818591%
  regions, above unchanged floors. No hosted failure or rerun.
- Exact final-head compiler/hello/agent sizes are 10,897,408 / 1,586,968 /
  3,199,712 bytes. All evidence is hashed; detached/profile builds are removed
  and workspace coverage cleaned. Root target is 12.74 GiB, free disk 80.2 GiB.
  Completion is recorded with work-only changes; no remaining work or blocker.
- Work note: `work/2026-09-08-pre-batch-1-items-6-7.md`.

## Pre-Batch-1 measurement publication (complete)

- Identical two-cast correction approved and applied at both clean source bases.
  The CLI regression fails before and passes after; compiler/runner code is unchanged.
- Both corrected release suites and original Array reports are contractual.
  No override, Rust exclusion or drift-triggered repeat was needed. All CPython
  and NumPy controls drift by less than 5%.
- Before/after fib/int32/int64 medians improve 19.06%/20.56%/15.69%; Array add
  is 7.17% slower and sum essentially unchanged. Separate standalone integer/Rust
  results remain diagnostic-grade with qualification limits disclosed.
- Full evidence, corrected-commit Git bundle and hashes retained. Chapters,
  READMEs, changelog, roadmap measured statuses, ADR-0064 and generated docs updated.
  Cargo's documented strip=none default was reconfirmed; size bytes retained.
- [PR #7](https://github.com/johnolafenwa/Aura/pull/7) merged as `052d342` after
  final-head CI `34102193853` passed on both platforms. The public docs deployment
  passed and the live Performance page contains the new values and evidence hash.
- Main CI `34109940364` passed on macOS and Ubuntu at merge commit `052d342`.
  Both corrected measurement checkouts and targets were removed after evidence
  verification; the exact source commits remain in the versioned Git bundle.
  Root target is 4.7 GiB with 92 GiB free. User files remain untouched.
- No remaining work, version bump, or tag. Final CI and cleanup are recorded in
  a work-only follow-up on main.
- Work note: `work/2026-09-07-foundations-measurements.md`.

## Pre-Batch-1 foundations items 1–4 (complete)

- Delivered Cranelift speed, the backend boundary inventory, nine pinned Rust
  baselines and three Rust-enabled runners, release/link tuning, and size evidence.
- No item reverted. Coverage floors remain 96.30/97.21/94.71; measured local
  coverage is 96.306815% lines / 97.210239% functions / 94.808289% regions.
- Local gates passed, including 385 forced parity fixtures, full serial workspace
  tests, release-profile direct/MIR diagnostics, 100 benchmark-tooling tests,
  all nine Rust smoke programs, packaging, docs, and audits.
- PR #6 merged as `50531b45797ae765ec8d885165c13042617ab567`; complete hosted
  branch CI `34063004465` and main CI `34067729115` passed on macOS and Linux.
- Final-head clean-ref sizes reproduced the published table. The canonical JSON
  and complete measurement handoff are recorded with the verified merge commit.
- Final coverage cleanup completed; `target/` is 4.7 GiB, with 65 GiB free.
- No implementation/integration work remains. Timing publication belongs to the
  separate post-reboot session; no release, version bump, tag, or reboot occurred.
- Work note: `work/2026-09-07-pre-batch-1-items-1-4.md`.

## Priority roadmap scheduling amendment (complete)

- Authorized scope: documentation-only ordering, pre-Batch-1 foundations,
  reconciliation markers, cross-ADR conflicts, and ADR-0064. Preserve the ten
  Approved Decisions and independent v0.3.3-preview release work.
- Verification passed: 16 scoped documents, 83 relative links/anchors, ten
  byte-identical Approved Decisions, scoped whitespace, and 15 identity tests.
- Commit only this amendment; scheduled compiler, benchmark, reference-agent,
  and release-profile implementation belongs to a later task.
- Work note: `work/2026-09-06-roadmap-amendment.md`.

## Approved roadmap ADR reconciliation (complete)

- Authorized scope: update design records to reflect the user's approved
  roadmap decisions; no compiler/runtime implementation or release changes.
- Updated ADR-0052–0056 and added ADR-0058–0063 for the previously unrecorded
  callable, initialization, context-manager, collection-loan, schema, and
  everyday-syntax directions. Related historical ADRs link to future extensions.
- Verification: 29 documents and 97 relative links/anchors checked; index,
  future-implementation status, fences, whitespace, and superseded wording
  checks pass. Detailed feature design and implementation remain future work.
- Work note: `work/2026-09-06-approved-roadmap-adrs.md`.

## Aura v0.3.3-preview loans/views release (complete)

- Completed authorized target: review ADR-0038, preserve the original coverage
  gates with additional tests, and publish `v0.3.3-preview` following the user's
  explicit release authorization on 2026-09-06.
- Release metadata, manifests, locks, installer, Manual stamps, platform guides,
  generated agent documentation, packaging tests, and changelog were advanced
  together.
- Required publication gate: focused release checks, one complete local CI run,
  one complete green hosted CI run for the exact candidate commit, then an
  annotated tag-triggered prerelease and public artifact/checksum verification.
- The complete local `npm run ci` gate is green. Compiler coverage is
  96.307730% lines, 97.210239% functions, and 94.810026% regions, passing the
  unchanged 96.30%/97.21%/94.71% floors after meaningful diagnostic, cleanup,
  and symbolic-contract tests were added.
- The current review found and fixed cumulative symbolic returned-view path
  expansion before common MIR validation, with test-first regressions through
  in-memory, serialized, and direct-native public boundaries. An independent
  post-fix static review found no remaining scoped bypass or regression.
- Daybreak review traced a timing-only queue-default CLI failure under the full
  parallel gate to scheduler-thread contention. Its test now requests one Aura
  worker while retaining the product watchdog and passes in both ordinary and
  coverage suites. Exact-candidate hosted Linux/macOS CI `34041067574`, Docs
  `34041067508`, and Tutorial Examples `34041067511` all passed.
- Annotated tag `v0.3.3-preview` points to implementation commit
  `d3cc6b96104dd597687a98e9624f800a0cb3cf1e`. Release workflow `34053461619`
  passed all three CLI builds and package smoke tests, published the GitHub
  prerelease and all six assets, and published extension `0.3.4` to Visual
  Studio Marketplace and Open VSX.
- All five downloaded packages passed `SHA256SUMS`; the public Apple-silicon
  archive passed the outside-checkout smoke test and reported the exact release
  version and commit. The public Marketplace and Open VSX VSIX downloads are
  byte-identical to GitHub's.
- Current review: `work/2026-09-06-adr0038-release-readiness.md`.
- Protected user files remain untouched: `personal/file_ops.au`, the untracked
  ADR-0022 draft, and the untracked `.swp` file.
- Work note: `work/2026-08-25-v0.3.3-preview-release.md`.

## ADR-0038 loans and views (complete)

- Implemented place identity for local/parameter/receiver roots, fixed class
  fields, fixed tuple positions, and contained reborrows, with conservative
  inferred last-use regions and disjoint-projection analysis.
- Implemented shared and mutable local views, returned receiver/parameter views,
  immediate write-through, trait origin-slot checking, early-exit/scope loan
  cleanup, and the `AU3010` view escape/provenance diagnostic family.
- Returned-view declarations permit control flow to select different fixed
  projections of one origin. MIR and direct execution hand off the exact
  selected projection while the checker conservatively locks the origin.
- Implemented exhaustive shared/mutable/owned lambda capture lists, shared- and
  mutable-repeatable call kinds, consuming mixed environments, task/Transfer
  rejection, and exact-once closure-loan teardown.
- MIR execution and direct native builds share explicit loan lowering and pass
  local, returned, method, tuple, reborrow, and closure write-through probes.
  Analysis/LSP, TextMate syntax, snippets, and semantic-interface schema 6 are
  updated.
- The ADR is ratified. The Manual, tutorials, maintained example, generated
  agent documentation, language server, and editor tooling are updated in the
  same change family.
- Independent implementation reviews, a final Sol Max review, and a Daybreak
  vulnerability review are closed. Review fixes cover returned-view ownership/storage, exact nested
  last use, reborrow suspension, trait and module-qualified contracts, precise
  footprints, closure-loan moves/aggregate escape/canonical capture sources,
  capture acquisition order, MIR authority validation, returned-view
  forwarding, direct control-flow parity, LSP provenance/completion, contextual
  TextMate scopes, and maintained documentation drift. Follow-up fixes also
  cover selected-path cleanup in nested control flow, outgoing-return cleanup,
  grouped closures, closure-held child suspension, tuple-index reborrowing,
  non-consuming non-Copy tuple views, multi-alternative forwarding, wrapped
  aggregate escape, canonical mutable-view capture writeback, call-frame-scoped
  projection handoff, dynamic capture descriptors, lexical-local-first callee
  resolution, Copy-view escape, loan-bearing closure flow, and path-local
  branch expiry.
- The checked-source forwarding panic is repaired as a correctness defect. A
  follow-up availability finding in adversarial serialized-MIR loan-path
  expansion is fixed by deduplicating projections and enforcing a 4 MiB
  cumulative expanded-path ceiling, including chained reborrows and active CFG
  state, before allocation in both validation and execution. A compact
  serialized regression under 64 KiB proves rejection while an ordinary
  serialized control still executes.
- Whole-function MIR validation now covers duplicate labels, every successor,
  canonical/type-valid projections, and unreachable blocks. Direct lowering
  uses reachable CFG-propagated view state instead of storage-order-global
  metadata, and returned-view handoff is scoped to the active call frame.
- Final review-fix verification is green: 137 focused ADR-0038 compiler tests,
  all 1,819 compiler library tests, CLI integration coverage with 371/374
  passing under parallel load and all three timing-sensitive cases passing
  exact isolated reruns, 31/31 CLI unit tests, native-codegen acceptance,
  111 LSP tests, and 27 extension tests. The two subsequently added CLI
  regressions for trait-order identity and projected operator writeback pass on
  both backends. The complete forced MIR/direct runtime-fixture matrix passes
  with fallback disabled and local loopback enabled (1/1 aggregate,
  1,186.97 seconds). Reference integrity, all 340 tutorial fences, all 129
  verified Aura Manual blocks, generated LLM-document freshness, the
  production docs build, formatting, and Clippy with warnings denied pass.
- The earlier implementation baseline also recorded a green forced MIR/direct
  fixture matrix, 100% LSP coverage, compiler coverage of 94.78% regions,
  97.23% functions, and 96.37% lines, plus zero npm vulnerabilities after the
  compatible `nanoid` update. Coverage was not repeated for this review-fix
  pass; the full forced-backend matrix was repeated and passed.
- Fresh independent post-fix semantic, returned-view, public-MIR,
  native-parity, and TextMate audits confirm their original repros are closed;
  the one order-sensitive trait-summary residual found during recheck and the
  projected `BorrowMut` operator mismatch exposed by the exhaustive parity
  matrix were fixed and regressed before completion.
- Protected user files remain untouched: `personal/file_ops.au`, the untracked
  ADR-0022 draft, and the untracked `.swp` file.
- Work notes: `work/2026-08-16-adr0038-loans-and-views.md` and
  `work/2026-08-17-adr0038-review-fixes.md`.

## ADR-0045/ADR-0049 checkpoint cleanup (complete)

- Ratified ADR-0045 as Aura 0.3's binding testing and assertion-introspection
  contract after the completed local matrix and one complete green hosted CI
  run on Ubuntu and macOS.
- Explicitly accepted all six checkpoint choices: parameter registration,
  `-k` selection, operand rendering bounds, lifecycle-failure precedence,
  isolated/capture-free cases, and JSON result schema 1.
- Formally recorded ADR-0049's class-pattern deferment. Aura 0.3 continues to
  reject positional and named class patterns; any implementation requires a
  future dedicated ADR covering match exposure and capability behavior.
- Updated the ADR index, conformance ledger, generated LLM documentation, and
  reference-integrity regression. No compiler or runtime behavior changed.
- Protected user files remain untouched: `personal/file_ops.au` and the
  untracked ADR-0022 draft.
- Work note: `work/2026-08-15-adr-checkpoint-cleanup.md`.

## Compiled-language positioning sweep (complete)

- Authorized target: lead every maintained user-facing surface with Aura's
  current identity as a compiled, statically typed programming language; place
  the systems-language ambition exclusively in a clearly labeled long-term
  direction that names operating systems and device drivers.
- Updated the root README, VitePress homepage and metadata, Why Aura page,
  tutorial overview, ML infrastructure roadmap, VS Code listing, extension
  metadata, and generated AI-agent documentation source.
- Added positioning regressions for the homepage, site metadata, extension
  listing, and generated `llms.txt` summary. Focused tests are green.
- Verification is green: 19 VitePress component/positioning tests, 15 identity
  tests, LLM generation and freshness checks, all 24 extension tests, the
  production documentation build, Manual reference integrity, all 336 tutorial
  fences, and VSIX packaging.
- The change is documentation and listing metadata only, so the focused gates
  replace an unrelated full compiler/runtime CI run. The user authorized a
  direct push to `main`.
- Historical proposals, ADRs, work notes, and CHANGELOG entries remain
  unchanged. Protected user files remain untouched: `personal/file_ops.au` and
  the untracked ADR-0022 draft.
- Work note: `work/2026-08-05-compiled-language-positioning.md`.

## Aura v0.3.2 repair and extension 0.3.3 release (complete)

- Authorized target: fix every compiler, tutorial, and editor defect found by
  the 2026-08-04 tutorial/manual/compiler audit; publish the corresponding Aura
  and VS Code extension releases; do not pause for further authorization.
- Compiler work: regress and repair module-constant collection algorithms that
  pass checking but fail in MIR/direct execution, plus module-constant
  comprehensions that currently panic both execution paths.
- Editor work: preserve member completion through incomplete or otherwise
  diagnostic-bearing buffers, highlight builtin functions, and correct the
  extension-client disposal lifecycle.
- CLI work: add `aura upgrade` as the supported command for upgrading an
  installed Aura toolchain to the latest published release.
- Documentation work: align all tutorial claims and inline examples with the
  normative Manual and current compiler, and add executable tutorial-fence
  integrity coverage so the drift cannot recur.
- Release target: Aura `v0.3.2-preview` and extension `0.3.3`, because the
  currently published identities are Aura `v0.3.1-preview` and extension
  `0.3.2`.
- Verification: module-constant fixes pass on both backends; the
  `aura upgrade` tests are green and `aura update` is rejected; 111 compiler
  analysis tests, 109 LSP tests, 24 extension tests, 45 release tests, all 336
  tutorial fences, Manual reference integrity, generated LLM artifacts, and
  the production documentation build are green. The clean complete local gate
  is green, including forced backend parity, compiler coverage at 96.31% lines,
  97.22% functions, and 94.74% regions, plus LSP coverage at 100%.
- Exact-candidate hosted CI run `30962972180` is green on Ubuntu 24.04 and
  macOS 15. PR #5 merged at `504bb06fcc96`; annotated unsigned tag
  `v0.3.2-preview` targets that exact commit.
- Release workflow `30968287811` is green. The GitHub prerelease, three native
  archives, docs archive, VSIX, and `SHA256SUMS` are public and verified. The
  public installer reports `aura 0.3.2-preview (504bb06fcc96)` and exposes
  `aura upgrade`.
- Visual Studio Marketplace and Open VSX serve the byte-identical extension
  version 0.3.3 package at SHA-256
  `0e4a7922bd5fc54862fd468e54e12696bb040d459e0c1fb0ae05c5840f830799`.
- Protected user files remain untouched: `personal/file_ops.au` and the
  untracked ADR-0022 draft.
- Work note: `work/2026-08-04-tutorial-editor-runtime-repair-release.md`.

## F-string interpolation highlighting (0.3.2 published)

- Authorized target: correct the reported VS Code syntax-highlighting defect
  where `f"Lang: {lang}"` colored the interpolation braces and expression as
  ordinary string text.
- The canonical `source.aura` grammar now assigns standard format-placeholder
  scopes to `{` and `}`, an embedded-expression scope to the interpolation,
  and expression scopes to identifiers and operators. Doubled literal braces
  remain string escapes.
- A Dark+ Shiki regression pins visibly distinct colors for string text,
  braces, and the embedded identifier. Extension structure tests pin the same
  scopes, and the packaged VSIX contains the corrected grammar.
- Focused extension tests and packaging are green. The user authorized an
  extension-only 0.3.2 publication to both marketplaces. The compiler and CLI
  remain Aura 0.3.1-preview.
- Extension-only Release run `30954401440` is green at `4fb9b5d`; the CLI and
  GitHub Release jobs were skipped. Docs run `30954403228` built and deployed
  the shared grammar successfully.
- Visual Studio Marketplace and Open VSX both publicly report version 0.3.2.
  Their downloadable VSIX packages are byte-identical at SHA-256
  `9ded50ce24dcf599938fd40bdd09ed3f664c5435db10aaf5a93320a0bd8db66e`
  and contain the corrected interpolation scopes. The local VS Code
  installation was upgraded from 0.3.1 to 0.3.2 through the public listing.
- Protected user files remain untouched: `personal/file_ops.au` and the
  untracked ADR-0022 draft.
- Work note: `work/2026-08-04-fstring-interpolation-highlighting.md`.

## Aura v0.3.1-preview release (complete)

- Authorized target: publish Aura v0.3.1-preview, including compiler archives,
  documentation, checksums, and version 0.3.1 of the VS Code extension to both
  public marketplaces. No new language feature is in scope.
- Coordinated crate, npm, LSP, extension, Manual, installer, download, and
  release-process identities are now 0.3.1 / v0.3.1-preview.
- The changelog records the top-level script-local fix, direct integer-call
  equality parity, required LSP semantic-interface documentation, `.au` file
  icon, and the maintained documentation improvements since v0.3.0-preview.
- Focused release metadata, packaging, extension, and reference checks are
  green. Exact-candidate hosted CI run `30943450655` is green on Ubuntu 24.04
  and macOS 15 at `fcf8af9c`; documentation run `30943450659` is also green.
- Annotated unsigned tag `v0.3.1-preview` targets
  `fcf8af9c39713d15e6a1e4a872b38db23995b02b`. Release workflow
  `30951424421` is fully green and published the GitHub prerelease, three CLI
  archives, documentation, `SHA256SUMS`, and the VSIX.
- Every public checksum verifies. The downloaded Apple-silicon CLI archive and
  deployed installer report `aura 0.3.1-preview (fcf8af9c3971)` and pass the
  packaged direct-backend smoke. Visual Studio Marketplace and Open VSX both
  publicly report `JohnOlafenwa.vscode-aura-lang` version `0.3.1`.
- The tag is unsigned by choice because no signing identity is configured in
  this checkout.
- Protected user files remain untouched: `personal/file_ops.au` and the
  untracked ADR-0022 draft.
- Work note: `work/2026-08-04-v0.3.1-preview-release.md`.

## Compiler review fixes, LSP docs, and VS Code icon (local verification complete)

- Authorized target: fix plain reassignment of an existing top-level `mut`
  script local and investigate the reported `own self` call that produced an
  `AU2001` unknown-name diagnostic.
- Parser and execution regressions pin `mut count = 0`,
  `count = count + 1`, and `count += 1` as one mutable script local. The
  program now prints `2` on the MIR and direct backends.
- The `own self` report crosses Aura's module-constant initialization boundary:
  `c` is a top-level script local, while a fresh bare `x = ...` declares a
  module constant that initializes first. It now receives a focused `AU2001`
  diagnostic with the valid `mut x = ...` and `main` repairs. It is not
  classified as a move from immutable module storage.
- Compiler unit, fixture, backend, CLI parity, and LSP regressions are green.
  Manual, Learn, generated LLM documentation, reference replay, docs build,
  formatting, Clippy, extension packaging, and hygiene checks are green.
- The VS Code language contribution now assigns Aura's existing mark to `.au`
  files in both light and dark Explorer themes. A manifest regression pins the
  icon paths and verifies the packaged source asset exists.
- Direct lowering now preserves `int32` and `uint64` function-call result types
  when `==` or `!=` supplies a contextual literal. Plain, reversed, chained,
  and assertion comparisons are pinned on both backends.
- The Manual and language-server README now show the required
  `semantic_interface_version: 5` field in JSON-lines requests. A reference
  regression parses the examples and pins the exact version.
- Protected user files remain untouched: `personal/file_ops.au` and the
  untracked ADR-0022 draft.
- Hosted CI run `30934099472` is green on Ubuntu 24.04 and macOS 15. The local
  full-gate attempt exhausted disk on stale generated artifacts; those were
  cleaned and the affected forced-backend parity stage passed on retry.
- Work note: `work/2026-08-04-top-level-script-binding-fixes.md`.

## Landing-page language positioning (complete)

- Authorized target: describe Aura as a simple and safe compiled systems
  language for agents and frontier ML systems, with syntax similar to Python,
  ownership similar to Rust, and task-based concurrency similar to Go.
- The hero now leads with “Simple, safe systems programming.” and states all
  three language influences directly. Supporting benefits explain familiar
  syntax, deterministic ownership without garbage collection, and scoped task
  concurrency.
- The compact Python/Rust comparison remains in place. Go's influence is now
  explicit in the hero, the task-concurrency benefit, and the supporting copy,
  alongside Aura's scoped `TaskGroup` contract.
- The landing-page regression suite, generated LLM artifacts, production docs
  build, desktop render, and 390-pixel render are green. No page-level
  horizontal overflow was introduced.
- Protected user files remain untouched: `personal/file_ops.au` and the
  untracked ADR-0022 draft.
- Work note: `work/2026-08-04-landing-positioning-refinement.md`.

## Platform installation, Aura highlighting, and agent docs (complete)

- Authorized target: publish detailed macOS, Linux, Windows-through-WSL, and
  VS Code extension installation documentation; replace Python highlighting
  on Aura examples with a native VitePress Aura grammar; push and merge without
  user intervention. No language feature or compiler behavior is in scope.
- Test-first contracts pin all five installation pages, current release
  commands, platform prerequisites, VS Code registry/CLI/VSIX/WSL paths, the
  `source.aura` grammar, canonical fence labels, and navigation.
- VitePress now consumes the VS Code extension's maintained TextMate grammar
  directly. The documentation site and editor therefore use one syntax source.
- All 619 maintained `python` fence labels across docs and tutorials are now
  `aura`; 673 canonical Aura fences remain and the historical proposal is
  untouched. Reference tooling no longer interprets Python as Aura, and an
  identity guard prevents reintroduction.
- The installation hub and platform guides cover architecture checks,
  prerequisites, checksum-verified installation, PATH persistence, native
  build toolchains, upgrades, WSL 2 setup, WSL filesystem placement, remote
  extension installation, and troubleshooting.
- The homepage now gives AI agents a prominent entry point for `llms.txt` and
  `llms-full.txt`, explains when to use each file, and provides a copyable
  instruction that treats the linked Manual as normative. The hero links
  directly to this section.
- A dedicated installation rail directly below the homepage hero actions links
  macOS, Linux, Windows-through-WSL, and VS Code users to the right guide. The
  Learn installation chapter repeats those platform routes and now includes a
  complete VS Code setup section, including `aura lsp` and remote WSL setup.
- Focused tests, generated LLM artifacts, the `/Aura/` production docs build,
  complete reference replay, 22 extension tests, six local HTTP routes,
  desktop rendering, and 390-pixel rendering are green. PR #4 merged at
  `d9cac8a`; its documentation workflow is green. The direct-to-main homepage
  follow-ups were authorized by the user. The installation navigation has
  focused route/responsiveness tests, rendered desktop and mobile verification,
  and current generated LLM documentation.
- Protected user files remain untouched: `personal/file_ops.au` and the
  untracked ADR-0022 draft.
- Work note: `work/2026-08-04-installation-and-aura-highlighting.md`.

## Aura v0.3.0-preview release (complete)

- Authorized target: prepare and publish Aura v0.3.0-preview without adding
  language features, run one complete verification, publish the GitHub
  prerelease and version 0.3.0 of `JohnOlafenwa.vscode-aura-lang` to Visual
  Studio Marketplace and Open VSX, then verify every public artifact.
- The prerequisite merged-main CI run `30854235277` is green on Ubuntu 24.04
  and macOS 15. Release preparation completed on
  `codex/v0.3.0-preview-release`; exact candidate `8dd97c59` is merged to
  `main`.
- Product manifests already agree on 0.3.0. Release-only work stamps packaged
  binaries as `0.3.0-preview`, moves the public installer and maintained
  documentation to the 0.3 preview, and retains `0.3.0-dev` for ordinary
  source builds.
- The tag-triggered workflow built and smoke-tested three CLI archives,
  packaged the documentation and VSIX, generated and verified `SHA256SUMS`,
  published a GitHub prerelease, and published the same VSIX to both
  configured registries.
- No tag-signing identity is configured, so the annotated tag will be unsigned
  by choice. One complete hosted CI run on the exact candidate is the required
  broad verification; focused release and packaging checks run locally.
- Focused release, identity, reference, documentation, workflow, shell,
  formatting, extension, native archive, and installed archive-smoke checks are
  green. The one complete exact-candidate hosted gate, run `30860733864`, is
  green on Ubuntu 24.04 and macOS 15 at `8dd97c59`.
- Annotated unsigned tag `v0.3.0-preview` targets `8dd97c59`. Coordinated
  release run `30866580337` is green. The public GitHub prerelease contains all
  six expected assets, every checksum verifies, the deployed installer and
  Manual identify the exact release, and extension version 0.3.0 is available
  from Open VSX and the Visual Studio Marketplace package endpoint.
- Protected user files remain untouched: `personal/file_ops.au` and the
  untracked ADR-0022 draft.
- Work note: `work/2026-08-03-v0.3.0-preview-release.md`.

## Batch S1: Aura 0.3 Python-surface program (complete; merged)

- Authorized target: complete the coordinated 0.3 breaking migration in the
  ratified order S2 → S1 → S3 → S4 → five design-only ADRs, obtain the required
  local and hosted evidence, report the checkpoint, and stop before ADR-0038
  loans, the P1 performance batch, or any 0.4 implementation.
- Preconditions are verified. Hosted runs `30738666230`, `30738666191`, and
  `30738666169` each passed Ubuntu 24.04 and macOS 15 at `cd93f221`; extension
  publication is complete. Batch work is isolated on the local-only
  `codex/batch-s1-python-surface` branch and will not be pushed without the
  user's authorization.
- The workspace, compiler, CLI, language server, VS Code extension, locks,
  Manual stamp, and CLI version output are moving to Aura 0.3.0 development
  identity before semantic migration. The published 0.2.0 preview release and
  its historical packaging checks remain intact.
- Compiler coverage floors stayed frozen during implementation at 96.28%
  lines, 97.20% functions, and 94.62% regions. The one-time checkpoint
  re-ratchet is complete at 96.30% lines, 97.21% functions, and 94.71%
  regions.
- User amendment: Aura has no users and carries no backward-compatibility
  burden. The prior surface is treated as though it never existed: no aliases,
  shims, reserved spellings, specialized retirement diagnostics, fix-its,
  grace periods, or public migration guidance. `list.remove(x)` activates for
  integer lists in the same migration as every other element type; the
  internal repository rewrite changes old index-removal calls to `pop(index)`.
  Focused tests run continuously, while the expensive full local gate is
  reserved for completed migration families and checkpoint. The user confirmed
  this as the standing policy on 2026-08-03; Accepted ADR-0057 is binding.
- Current phase: S2's unified `int64` index domain and S1's canonical
  `list`/`dict`/`set`/`str` surface are implemented across the compiler, both
  backends, fixtures, diagnostics, examples, tutorials, Manual, LSP, and editor
  tooling. The coordinated S1/S2 family is committed and merged locally with
  the landed documentation/CI pull request. S3 is implemented: the 17-test
  runner suite covers discovery, filtering, JSON, lifecycle hooks, and
  parametrized registration; assertion introspection now preserves once-only
  evaluation and produces typed, bounded operand records with byte-identical
  focused MIR/direct human output. The focused compiler assertion partition is
  11/11 green, the MIR-runtime and native-runtime partitions are 130/130 and
  182/182 green, the complete compiler library suite is 1,512/1,512 green, and
  the CLI once-only/backend-parity and JSON-runner tests pass. Both new
  run-fail fixtures are byte-identical across forced MIR/direct execution. The
  LSP is 102/102 at 100% coverage, the extension is 21/21, and the 38-page
  executable reference gate is green.
  The checkpoint-wide forced-backend matrix and full local/hosted gates have not
  run for S3. S4 feature implementation is otherwise substantially complete.
  Import aliases and focused keyword-only rejection, integer bases/separators,
  power, bitwise and checked/wrapping/saturating shifts, `round`, `divmod`, raw
  and triple-quoted strings, practical static f-string specifications, match
  guards, or-patterns, and generic module constants are implemented across the
  applicable checker, analysis, MIR, direct backend, fixtures, examples,
  tutorials, Manual, LSP, and editor surfaces. Float power executes at its
  destination width; exact wide-integer formatting does not round through
  binary64; mutable match guards write back on false, trap, propagation, and
  selected-arm exits; non-Copy module constants retain one shared defining
  storage identity. The semantic tooling/cache schema is version 5. The public
  example and fixture path inventory uses canonical list/dict/set/shared/mut
  names with a permanent clean-slate filename gate. ADR-0052 through ADR-0056
  contain implementation-adoption sections with no compatibility or migration
  surface. The `math` module's eleven exact float64 functions and four exact
  constants are implemented over the generic constant foundation. The testing
  reference freeze, robust wrapped reference assertions, and focused
  warning-denied Clippy are complete. ADR-0045 remains Provisional until its
  P1-P6 answers pass the final matrix/gates, and ADR-0049's class-pattern
  disposition remains provisional;
  guards and or-patterns themselves are accepted and implemented. Generated
  `llms.txt`/`llms-full.txt`, combined reference/editor/cache verification, and
  the pre-closure forced-parity/documentation gates are green. The exact
  closure-tree coverage gate passes 361 CLI and 1,659 compiler tests. The
  final exact-tree `npm run ci` gate is green at `5ee64cd`, including forced
  backend parity, editor tooling, reference integrity, docs, audits, Clippy,
  hygiene, and coverage at 96.304488163144% lines, 97.216796875% functions,
  and 94.717811553593% regions. No synthetic tests were added. S1.1 closed the
  remaining checkpoint findings, and pull request 2 merged the completed
  branch at `7d641f0`. The user made one complete hosted run the standing
  completion policy in place of repeated consecutive reruns.
- Protected user files remain untouched: `personal/file_ops.au`, the untracked
  ADR-0022 draft, and `fc2_direct.out`.
- Work note: `work/2026-08-02-batch-s1-python-surface.md`.

## Batch S1.1: checkpoint findings closure (complete; merged)

- Authorized target: close equality gating, format zero-padding and literal
  diagnostics, root match binding patterns, the 0.3 reference restamp,
  ADR-0045's example, bounded-blocking-pool classification, and the Aug 3
  Safety workflow failures before the S1 merge.
- Standing clean-slate policy is confirmed and recorded in Accepted ADR-0057.
- S1.1-a equality gating is implemented at the common equality-obligation
  boundary. AU2008 now blocks callables, `random.Rng`, opaque FFI handles, and
  containing aggregates across list search, membership, set insertion,
  dictionary-key use, and direct equality. Twelve closure/Rng surface fixtures
  and the forced MIR/direct diagnostic-parity test are green; the complete
  semantic checker partition is 331/331 green. The stale Rng identity run-pass
  fixture is replaced by a rendering fixture and a direct AU2008 rejection.
- S1.1-b implements Python-compatible sign-aware numeric zero padding. Focused
  runtime tests and the MIR/direct fixture are green. Raw `rf`/`fr` and
  triple-quoted f-string prefixes now receive precise AU1002 diagnostics, and
  the reference records the explicit-type requirement for comma grouping.
- S1.1-c implements root binding patterns for statement and expression
  matches. Guarded bindings expose the whole scrutinee without contributing to
  exhaustiveness; unguarded bindings are final catch-alls. Copy, shared,
  `own`, and `mut` capabilities execute identically in MIR and direct mode.
- S1.1-d inspected all 39 Manual pages and migrated all 91 stale 0.2
  references across 32 affected pages to the 0.3 development contract. The
  CLI version example now matches `aura 0.3.0-dev`, generated LLM artifacts
  are current, and the identity gate pins the 39-page inventory plus absence
  of stale 0.2 Manual prose without misclassifying third-party versions.
- S1.1-e's ADR-0045 trailing-comma example is corrected. The two bounded-pool
  watchdogs passed three independent isolated reruns apiece across MIR,
  direct, and standalone paths, classifying the checkpoint reports as mutual
  host-contention flakes rather than product failures; the established
  narrow shared guard remains the correct disposition.
- The Aug 3 Safety failure is locally dispositioned. Fuzz now selects its
  pinned nightly and explicit GNU target; ASan/TSan sanitizer flags apply to
  target crates without contaminating host build tools; and a coverage-only
  live-value guard found and closed the test-only 18-value and 53-value FFI
  harness leaks. Hosted repair run `30802829724` proved the directly
  instrumented TSan scheduler partition 274/274 and the ASan native-runtime
  FFI partition 7/7, then exposed nested Aura/Cargo integration builds
  inheriting the parent sanitizer ABI without its `-Zbuild-std` contract. The
  final scripts retain those complete directly instrumented boundaries and no
  longer launch a second Cargo process. Both fuzz targets explicitly use the
  installed `x86_64-unknown-linux-gnu` target. Hosted run `30819818749` proved
  all four fuzz/sanitizer jobs and exposed an independent workflow-budget
  defect: the stress job reached iteration 16/50 before its 45-minute timeout,
  while one stale exact filter ran zero tests. The filter now resolves to the
  maintained one-worker fairness regression, the hosted count is ten complete
  repetitions of all three tests, and a regression pins both the resolved
  names and budget. Focused metadata, shell-syntax, and workflow checks are
  green. Hosted Safety run `30823933687` is fully green, including ASan, TSan,
  both fuzz targets, scheduler stress, the scheduler model, and the benchmark.
- The final local gate is green. It covers 31 Aura unit tests, 362 CLI tests,
  1,663 compiler tests, the complete forced MIR/direct parity matrix, 107 LSP
  tests at 100% coverage, 22 extension tests, all 39 Manual pages and 270
  fenced blocks, the documentation build, both dependency audits,
  warnings-denied Clippy, and hygiene. Exact compiler coverage is
  96.303181376484% lines (91,176/94,676), 97.23532281671817% functions
  (5,979/6,149), and 94.722310489708% regions (134,141/141,615). Hosted CI
  attempt 2 of run `30823914449` then found macOS's variable runtime profile
  two lines below the 96.30% floor after every behavioral test passed. Two
  observable runtime-value regressions now pin exact Duration-to-binary64 carry
  normalization and the `Array` numeric-cast diagnostic source type. The exact
  corrected coverage gate is green at 96.306350078161302% lines
  (91,179/94,676), 97.235322816718167% functions (5,979/6,149), and
  94.723722769480631% regions (134,143/141,615). No synthetic coverage test or
  justified exclusion was added; the frozen floors did not change. Hosted run
  `30841047064` proved the correction on macOS at 96.305293844268874% lines,
  then encountered newly published npm advisories at the later audit stage.
  The lockfile now selects fixed transitive releases `brace-expansion` 5.0.9
  and `postcss` 8.5.25; a clean `npm ci` and complete npm/Rust audit gate are
  green with zero npm vulnerabilities.
- The one required complete hosted proof, run `30846511697`, is green at final
  code/lock commit `b5831ab`. Ubuntu 24.04 completed in 1:40:17 with
  96.306350078161302% lines (91,179/94,676), 97.235322816718167% functions
  (5,979/6,149), and 94.725135049253268% regions (134,145/141,615). macOS 15
  completed in 1:06:21 with 96.304237610376447% lines (91,177/94,676),
  97.235322816718167% functions (5,979/6,149), and 94.722310489708008% regions
  (134,141/141,615). Both full gates and the companion Docs run `30846511698`
  are green with zero npm vulnerabilities. No consecutive reruns were
  requested under the user's one-run policy.
- Push and pull-request authorization is explicit. The user's standing policy
  now requires one complete green hosted CI run on both operating systems;
  repeated consecutive reruns are not required. That run completed, and pull
  request 2 merged the checkpoint at `7d641f0`.
- Protected user files remain untouched: `personal/file_ops.au`, the untracked
  ADR-0022 draft, and `fc2_direct.out`.
- Work note: `work/2026-08-03-s1.1-checkpoint-findings-closure.md`.

## Hosted CI path filtering (complete)

- Authorized target: prevent documentation, README, work-note, and passive
  repository-metadata changes from launching the complete Linux/macOS gate.
- The full CI workflow now runs for pull requests with code-bearing paths and
  for matching pushes to `main`. Feature-branch pushes no longer duplicate the
  pull-request run.
- Pure Markdown, `docs/**`, `work/**`, the license, Git metadata, editor
  metadata, issue/PR templates, and CODEOWNERS are excluded from the full
  matrix. Compiler, runtime, examples, tutorials with non-Markdown assets,
  packages, tooling, scripts, dependencies, and workflow changes remain in
  scope.
- The Docs workflow covers maintained Markdown and VitePress changes while
  excluding internal work notes, GitHub templates, and AGENTS.md. It builds the
  site and validates the Manual inventory, hashes, page roles, and normative
  structure without compiling the Aura toolchain.
- Verification: 34 release/workflow regressions, Manual inventory over 38
  pages and 261 fences, the production VitePress build, and
  `github-actionlint` are green.
- Work note: `work/2026-08-02-ci-path-filtering.md`.

## Landing page, installer, and documentation voice (complete)

- Authorized target: make the landing page explain Aura's benefits around
  democratized systems programming, Python-like readability, Rust-style
  safety, native compilation, static typing, deterministic ownership, no
  garbage collector, and reliable ML/agent infrastructure; add a top-level
  curl installation path and Python/Rust/Aura comparison; remove the landing
  benchmark table; move performance evidence and forward optimization work to
  the Manual; and remove unnecessary contraction-heavy comparison prose.
- The hero now leads with “Python-like code with Rust-style safety,” followed
  by the complete compiled/static/no-GC/ownership pitch for ML systems and
  agents. The landing body explains the democratization goal, compares Python,
  Rust, and Aura across seven dimensions, and names concrete model-serving,
  agent-runtime, worker, tool, process, queue, and networking use cases.
- The hero contains a responsive, accessible curl command bar with a tested
  copy interaction. `docs/public/install.sh` is a real POSIX installer for
  Linux x64, macOS x64, and macOS arm64. It selects the release archive,
  downloads `SHA256SUMS`, verifies with `sha256sum` or `shasum`, and installs
  the CLI plus its native runtime under `~/.local` or `AURA_INSTALL_PREFIX`.
- Performance measurements are absent from the landing and root README. The
  new Manual Performance chapter centralizes the current protocol, integer,
  and Array evidence, calls out the measured task and Array gaps, and records
  the optimization direction for later releases. It is classified as a
  structural Manual page in the reference-integrity sidecar.
- Voice sweep: the maintained reader surfaces began with two literal English
  contractions and 81 `rather than` / `instead of` constructions. README,
  landing, positioning, Downloads, Learn, tutorials, and the examples guide
  now contain zero of either class. Normative Manual contrasts remain where
  they distinguish exact semantic outcomes.
- Verification is green: all 32 release-packaging/installer regressions,
  `npm run docs:build`, full reference integrity over 38 Manual pages and 261
  fences, identity/reference supporting tests, and owned-file diff hygiene.
  Browser checks at 1280x720 and 390x844 covered the hero, copy state,
  responsive comparison table, and Performance route/navigation.
- Work note: `work/2026-08-02-landing-page-and-documentation-pitch.md`.
- Protected user files remain untouched: `personal/file_ops.au`, the untracked
  ADR-0022 draft, and `fc2_direct.out`.

## Extension marketplaces and hosted-CI singleton reliability (complete)

- Authorized target: prepare `JohnOlafenwa.vscode-aura-lang` for the Visual Studio
  Marketplace and Open VSX; publish only from the Release workflow with
  visible secretless skips and a tag-based manual dispatch; close the hosted
  Linux diagnostic-channel test race and the macOS timing-margin flaky class;
  then prove three consecutive hosted CI runs green on both operating systems.
- E1-E4 implementation: the extension has the public publisher/display name,
  preview metadata, exact requested categories/keywords and repository links,
  standalone listing README, packaged MIT license, and a 256 px PNG rendered
  from the byte-identical deployed `aura-mark.svg`. The release workflow now
  validates the plain `0.2.0` VSIX identity and conditionally publishes to both
  registries, with a dispatch-only path for the existing preview release.
  Downloads and release-process pages are added and linked from the docs site.
- F1 diagnosis: test-only. Hosted Ubuntu logs show Dash's `Bad fd number` from
  the test helper's `eval ... >&$FD`; concurrent tests merely made the inherited
  channel descriptor exceed Dash's single-digit redirection syntax. Production
  writes to the inherited descriptor directly. The test now deliberately holds
  descriptors above 9 and its POSIX shell helper writes through `/dev/fd`; the
  focused high-thread macOS run and 100/100 Linux high-thread loop are green.
- F2 policy: preserve calibrated local margins and use four-times hosted
  discrimination windows across the complete wall-clock family, scaling the
  deliberately slow comparison operation with the limit so real regressions
  remain distinguishable. Bounded-queue ordering now uses an explicit
  host/program release handshake. Both hosted systems retain normal parallel
  Rust execution. Corrective run `30717422681` proved that per-binary guards
  plus whole-suite single-thread execution still failed four macOS timing
  cases, which is why that attempted policy was removed rather than extended.
- Focused proof is green: `vsce ls`, `vsce package`, extension/workflow tests,
  actionlint, both safepoint probes, all 1,499 compiler-library tests at 64
  test threads, and 100/100 Linux high-thread runs of the F1 family. Both
  required repository secret names are configured.
- Pre-correction exact full `npm run ci` was green: 336 CLI/runtime tests, 1,499 compiler
  tests, the forced parity matrix, 101 LSP tests at 100% coverage, 20 extension
  tests, compiler coverage at 96.28% lines / 97.21% functions / 94.62%
  regions, reference integrity, docs, audits, warning-denied Clippy, and
  hygiene.
- First hosted attempt at `24e048c` was correctly treated as evidence, not a
  completion: F1 passed, but Ubuntu exposed an x86-64-only direct-backend ABI
  limit for flattened mutable writeback and macOS exposed whole-suite timing
  contention. The x86 correction enables Cranelift's internal stack-return
  area and pins the three-result receiver shape; focused regressions are green.
- Corrective branch run `30717422681` proved the x86-64 regression green, then
  exposed a real package-command timeout defect on Ubuntu: killing the direct
  shell left its sleeping helper alive with inherited output pipes, so reader
  joins waited for the descendant. Timed package commands now run in a fresh
  Unix process group and timeout/error cleanup kills and reaps the whole tree;
  the regression uses a ten-second descendant and completes in about 60 ms.
- Corrective run `30718486470` exposed a Linux-only benchmark-monitor race
  before Rust tests: a naturally completed child remained momentarily in
  `/proc` as a zombie, whose status intentionally has no `VmRSS`. Zombie
  samples now use the same natural-completion path as a disappeared process;
  malformed live-process RSS remains a hard error. All 56 harness tests pass,
  including the exact zombie record and natural-completion regression.
- Current focused proof: the complete compiler-library suite passes under
  `GITHUB_ACTIONS=true` with 64 test threads; the prior macOS failures, both
  CLI safepoint probes, deterministic queue ordering, x86 codegen pin, package
  process-tree timeout, 21 release-workflow tests, and 56 runtime-harness tests
  are green.
- Standard-capacity proof run `30719290315` passed all 337 macOS CLI tests,
  including the complete timing family, then exposed an unrelated FFI
  test-isolation race. Parallel FFI tests could receive the same process-ID /
  clock-tick directory name and overwrite one another's `src/main.au`.
  Temporary packages now add an atomic sequence, claim the root exclusively,
  and have a deterministic same-timestamp isolation regression; all five FFI
  acceptance tests pass with 16 test threads.
- The first exact corrective-tree local gate passed every behavioral stage and
  stopped only on the coverage floor at 96.28% lines / 97.14% functions /
  94.61% regions. Coverage closure consolidated the hard-coded Cranelift flag
  error paths, removed an unreachable class-name-only trait-dispatch fallback,
  folded timeout cleanup into its caller, and replaced a child-side `pre_exec`
  closure with direct process-group configuration. The exact instrumented
  replay is green: 337 CLI tests, five FFI tests, 1,500 compiler tests, and
  96.29% lines / 97.21% functions / 94.62% regions. No synthetic coverage test
  or coverage exclusion was added.
- The final exact `npm run ci` replay is green: 337 CLI tests, five FFI tests,
  1,500 compiler tests, the 752.92-second forced parity matrix, 101 LSP tests at
  100% coverage, 20 extension tests, compiler coverage at 96.29% lines /
  97.21% functions / 94.62% regions, reference integrity, docs, audits,
  warning-denied Clippy, and hygiene.
- The first `f795eab` three-run streak was invalidated when proof-3 macOS run
  `30727321064` failed before Rust. The idle benchmark test fixture lived for
  only 50 ms after `READY`; hosted process-stat collection could consume that
  whole interval before its 10 ms stability assertion began. The fixture-only
  lifetime is now one second without weakening the asserted window. Twenty
  consecutive `GITHUB_ACTIONS=true` focused runs and all 56 harness tests pass.
- The remaining old-commit jobs exposed two more infrastructure limits. Four
  healthy jobs reached CI's 45-minute wall-clock cap during the complete cold
  gate, so the standard-runner job budget is now 90 minutes and is pinned by a
  workflow regression. Proof-2 Ubuntu run `30727320065` also found that the
  package tests mutated `XDG_CACHE_HOME`, `HOME`, and `AURA_GIT_TIMEOUT_MS`
  concurrently; the entire environment-mutating family now shares one lock.
  All 16 package tests pass 100/100 high-thread repetitions, and the 22-test
  workflow/packaging suite plus `github-actionlint` are green.
- The next streak ran all six standard jobs beyond the former 45-minute cap.
  Proof-2 macOS run `30730386579` then reached reference integrity after its
  Rust, parity, extension, and coverage gates passed, but the hosted image did
  not provide the `rg` command required by the checker. CI now installs pinned
  `ripgrep@14.1.1` on every matrix OS; a workflow regression and
  `github-actionlint` pin the environment prerequisite.
- Primary macOS observation job `91449588741` found a separate test-only race
  under single-threaded coverage: the Phase-5.8 select registration test used
  a 20 ms sleep to keep a losing task pending, but instrumented setup could
  consume the sleep before selection began. Deadline and cancellation losers
  now use explicit release channels. The test passes 100/100 hosted-mode runs
  and the exact LLVM coverage invocation without weakening its assertions.
- Proof-3 Ubuntu job `91449593795` completed all instrumented library tests and
  then found that the `native_runtime_ffi` ELF test executable did not export
  its no-mangle C helpers for the adapter's real `RTLD_DEFAULT` lookup. The
  compiler build script now applies `-Wl,--export-dynamic` only to Linux test
  targets. A cross-platform regression pins the link contract and all seven
  instrumented FFI tests pass locally; product binaries are unchanged.
- The first exact-SHA macOS proof jobs completed every substantive gate and
  then exposed a shallow-checkout hygiene defect: with only `HEAD` available,
  `git show --check HEAD` treated it as a root commit and scanned legacy
  whitespace across the entire tracked tree. CI now fetches depth two so the
  existing commit-level hygiene check sees the parent. A workflow regression,
  all 25 packaging tests, and `github-actionlint` pin the correction without
  rewriting historical examples or user-owned personal files.
- Ubuntu job `91459871235` passed every pre-coverage stage and was progressing
  through the instrumented compiler library when the initial 90-minute budget
  canceled it without a test failure. The complete cold gate now has a
  120-minute job allowance on the same standard runner class; individual test
  contracts, coverage floors, parity, and reference checks are unchanged.
- Standard-capacity sign-off is complete at `cd93f221`: exact-SHA runs
  `30738666230`, `30738666191`, and `30738666169` each passed Ubuntu 24.04 and
  macOS 15, and main run `30742009895` passed the same tree. The release asset
  preflight then found that the previously uploaded VSIX predates the publisher
  migration. The extension-only workflow path is being corrected to build the
  current VSIX from an explicit `source_ref` before the authorized
  Marketplace/Open VSX dispatch; the tag and GitHub Release remain unchanged.
  Run `30746127573` built and validated that fresh package, then Visual Studio
  Marketplace rejected the globally occupied internal name `vscode-aura`;
  Open VSX therefore did not run. The user selected `vscode-aura-lang` as the
  permanent replacement ID. The manifest, registry URLs, workflow guard, and
  regressions now pin `JohnOlafenwa.vscode-aura-lang` for the retry.
- Publication is complete. Release workflow run `30746408847` built the VSIX
  from immutable commit `d13acd7`, preserved the existing GitHub Release, and
  published version `0.2.0` successfully to both Visual Studio Marketplace and
  Open VSX. Both public listing pages and registry metadata endpoints resolve
  `JohnOlafenwa.vscode-aura-lang`.
- Work note: `work/2026-08-01-extension-publishing-and-hosted-ci-reliability.md`.
- Protected user files remain untouched: `personal/file_ops.au`, the untracked
  ADR-0022 draft, and `fc2_direct.out`.

## Hosted CI hotfix and voice cleanup (source complete; local release handoff in progress)

- Authorized target: close ANSI-contaminated native-link capture under hosted
  `CARGO_TERM_COLOR=always`, make the archive smoke test portable to Dash,
  harden workflows, record hosted-runner results as a definition-of-done gate,
  and remove defensive disclaimer riders from maintained user-facing prose.
- Hosted audit: every CI push run from 29 July through the preview-tag push was
  red while local gates were reported green. H1 affected the hosted macOS
  matrix and all release CLI archives; H2 affected Ubuntu's archive-smoke test.
  The release publish job was skipped and GitHub has no published release.
- H1-H3 focused status: Aura-spawned and packaging Cargo captures force
  terminal color off; ANSI parsing and control-token rejection are pinned;
  the smoke test double is POSIX `sh` and Dash-checked; CI/release workflows
  set color off; Docs uses the official Node 24 deploy-pages v5 pin.
- H5 sweep: 59 disclaimer sentences were removed or rewritten while retaining
  measurement provenance and factual scope: README 2, docs 36, tutorials 10,
  CHANGELOG 4, benchmark pages 7, and zero in examples, release notes, or
  llms/marketplace copy. The README heading qualifier was also removed.
- Focused compiler, packaging, identity, reference, docs, workflow, formatting,
  and diff gates are green. The exact full local CI gate is also green: 336
  CLI/runtime tests, 1,499 compiler-library tests, the complete forced
  MIR/direct matrix, 101 LSP tests, 19 extension tests, compiler coverage at
  96.28% lines / 97.21% functions / 94.62% regions, 100% LSP coverage,
  reference integrity, docs, audits, warning-denied Clippy, and hygiene.
  Remaining local handoff steps: one commit, stale remote-tag deletion, local
  retag, artifact/checksum rebuild, cleanup, and the final report.
- Hosted verification of the fixed commit remains pending because this task
  stops before pushing. After a future branch push, every expected run must be
  watched and audited with `gh run list` before completion is reported.
- Work note: `work/2026-08-01-hosted-ci-hotfix-and-voice-cleanup.md`.
- Protected user files and untracked files remain untouched.

## Aura identity migration (completed)

- Authorized target: atomically rename the product and language from Aurora to
  Aura before the first public `v0.2.0-preview` release. The `aura` CLI and
  `.au` extension stay unchanged; compiler crate/library/ABI names, cache and
  environment contracts, manifests, diagnostics, editor tooling, docs, URLs,
  and release artifacts move to the single Aura identity.
- Current documentation describes the implemented Aura surface directly.
  Removed-feature narratives and speculative-version commentary have been
  removed from maintained README, Manual, Learn, tutorial, example, and tooling
  prose. Existing ADR bodies, work logs, the proposal, and CHANGELOG retain
  truthful history; ADR-0042 and its index note are the explicit rename bridge.
- Pre-flip inventory is recorded in
  `work/2026-08-01-aura-identity-migration.md`: 6,174 identity-style source
  identifiers, 2,881 runtime symbols, 329 environment-variable tokens, 194
  manifest references, 10 manifest paths, 711 diagnostic-oracle tokens, 1,568
  documentation tokens, three old repository URLs, 1,746 identity-bearing
  paths, and 52 prose-review candidates.
- The compiler crate/library/ABI, cache and environment contracts, package
  manifests, diagnostics, editor tooling, docs/site, URLs, and release metadata
  now use Aura. A failing-first repository identity/content gate covers all
  maintained public Markdown; focused compiler, CLI, package, reference, LSP,
  extension, docs, release, formatting, and hygiene checks are green.
- The exact full `npm run ci` replay is green: 336 CLI/runtime tests, 1,499
  compiler-library tests, the forced MIR/direct matrix, 101 LSP tests, 19
  extension tests, compiler coverage at 96.28% lines / 97.21% functions /
  94.62% regions, LSP coverage at 100%, reference integrity over 37 pages and
  260 fences, all 683 manifests, docs, audits, warning-denied Clippy, and
  hygiene.
- Completed at `5d181e1`: atomic commit, local tag movement, native macOS/Linux
  archives, VSIX/docs artifacts, smoke validation, and `SHA256SUMS`. The hosted
  hotfix above supersedes that tag target before publication.
- Nothing was published. Protected user files remained untouched.

## v0.2.0-preview pre-publish patch

- Authorized target: close the queue-iteration oversubscription livelock if
  the scheduler repair is contained; stamp preview binaries with their source
  commit; mark GitHub publication as a prerelease with a generated checksum
  asset; close the listed release-truth polish; run exact full CI; move the
  still-local tag; rebuild and verify every local artifact; then stop without
  pushing or publishing.
- Queue-iteration diagnosis and disposition: fixed. Registered-producer
  iteration kept completed tasks in every scheduler wait. Once the first
  producer finished, its permanently-ready result made consumers loop through
  `wait_for_runtime_scheduler` without parking while other producers still
  needed workers. Iteration now snapshots only still-running producers before
  each wait. A failing-first CLI regression creates four more CPU burners than
  the host's actual default worker count and verifies the iteration consumer
  result on MIR and direct without overriding `AURORA_WORKERS`.
- Release identity: `aura version`, `--version`, and `-V` print
  `aura 0.2.0-preview (<12-hex-commit>)`. The build script derives the Git
  commit or accepts an explicit validated `AURORA_BUILD_COMMIT`; the hosted
  release job supplies its already-resolved immutable commit.
- Workflow and truth polish: publication sets `prerelease: true`, generates
  and verifies `SHA256SUMS` from the downloaded runner artifacts, and attaches
  it with the release assets. Handoff commands require `gh auth login` and
  `gh auth status`. The cold-cache concurrency test budget is 120 seconds.
  Backend parity reads the actual compiler archive path from Cargo's JSON
  artifact message. AU3002 says “shared values” with an explicit stable code.
  The historical proposal points to the maintained 0.1/0.2 contract.
- Tag signature decision: the repository has no configured signing key, GPG
  secret key, or SSH-agent identity, so the replacement tag is annotated and
  unsigned by choice.
- Focused verification is green: the failing-first livelock regression on
  both backends; version flags; the named cache-concurrency test; the
  Cargo-reported parity package helper; check-fail diagnostics; 16 release
  packaging/metadata tests; warning-denied Clippy; reference integrity over
  37 pages, 260 fences, and 126 verified blocks; docs build; workflow YAML;
  shell syntax; formatting; and scoped diff hygiene.
- The exact clean full-CI replay, local tag movement, and clean-tag artifact
  rebuild necessarily run after this commit exists. Their immutable SHA,
  checksums, and smoke results belong in the final user handoff rather than a
  self-referential source note. Nothing is pushed or published by this task.
- Work note: `work/2026-08-01-v0.2.0-preview-prepublish.md`.
- Protected user state remains outside the patch:
  `personal/file_ops.au` and the untracked ADR-0022 draft.

## Batch 6 of 6 (completed)

- Authorized target: close B6.0-a through B6.0-d, then implement Phase 7
  comprehensions, owned Vec/String slices, and contiguous numeric arrays;
  conduct the final fresh-eyes, performance, claims, and positioning audits;
  prepare and locally verify the 0.2.0 technical-preview release; and stop
  after the final report without pushing or publishing.
- Entry state: Batch 5 is accepted at `8131ebe`. ADR-0037 is Accepted.
  ADR-0038 is Accepted as a design whose implementation targets Aurora 0.3
  and is not authorized in the 0.2 cycle; all ten ratification questions are
  answered yes as recommended. Compiler coverage floors are frozen at
  `96.18/96.97/94.62` until the one-time final downward-truncated re-ratchet.
- Current stage: B6.0 is complete. Dedicated `AU2008` rejects
  equality and inequality over named functions and both closure kinds before
  backend selection; exact semantic, fixture, registry, and forced-backend
  parity checks pass. The first full gate found and closed two stale FFI
  closure assertions: callable equality now pins `AU2008` there while direct
  opaque-handle equality retains `AU2003`. ADR-0037 is recorded as Accepted,
  ADR-0038 has its exact design-only 0.3 status plus ten yes answers, and the
  retry, Vec callback, and nested-lambda documentation is synchronized. Every
  benchmark workload now uses a verified owned process-group cleanup guard;
  all 54 harness tests pass across success and abnormal exits. The baseline
  Mac rebooted at
  `2026-07-30 23:02:25 +0100`; the clean contractual schema-4 replay measured
  V6 whole-process medians of `36.691666 ms` / `14.837417 ms`, reproducing the
  accepted reactor-era baseline within `1.99%` / `1.12%`. The slower dirty
  pair is not a HEAD regression. All maintained runtime gates pass; only the
  already-withdrawn massive-concurrency RSS claim remains red. The first exact
  clean full-CI replay passed all behavior, parity, LSP, extension, and
  instrumented-test stages, then missed only the frozen compiler line/function
  floors at 80,456/83,656 lines (96.174811%), 5,345/5,513 functions
  (96.952657%), and 117,328/123,996 regions (94.622407%). Coverage inspection
  found one now-unreachable closure-capture recursion after callable equality
  gained precedence; it is replaced by an explicit non-structural `Closure`
  case rather than a synthetic test. Two exact malformed-lambda parameter
  diagnostics now provide observable parser coverage. Focused parser and FFI
  equality tests pass. The exact clean full-CI replay at `49ae8bb` is green:
  54 benchmark tests, 320 CLI tests, 1,386 compiler tests plus all integration
  targets, 6 retry tests, 4 FFI acceptance tests, 2 closure acceptance tests,
  659.88 seconds of forced MIR/direct parity, 97 LSP tests, 15 extension tests,
  both coverage gates, reference integrity, docs, both audits, warning-denied
  Clippy, and hygiene. Compiler coverage is 80,466/83,652 lines (96.191364%),
  5,345/5,512 functions (96.970247%), and 117,334/123,989 regions
  (94.632588%); LSP coverage is 100%. No synthetic coverage test or exclusion
  was added.

  Phase 7.1 comprehension implementation is complete across feature commit
  `c7170b5`, completion/coverage closure `e8c7af1`, and deterministic
  ADR-0035 coverage stabilization `5609d74`. The parser and AST accept eager
  list, set, and map
  comprehensions with progressive nested clauses, filters, recursive tuple
  targets, and multiline layout; rejected capability modifiers, generators,
  mixed literals, malformed clauses, and trailing commas have teaching
  diagnostics. Static semantics infer or contextually check `Vec`, `Set`, and
  `Map` results, require exact-Boolean filters, preserve progressive
  no-shadowing/non-leaking scope, and apply bare-loop ownership to Range,
  Vec, Set, Queue, enumerate, and zip. Owner-qualified semantic metadata
  records the result type plus each clause's binding type and Queue
  receive-ownership status. MIR lowering allocates one fresh owned result,
  reuses the statement-loop machinery for nested clauses, branches filters in
  execution order, and performs the ordinary Vec append, Set insertion, or
  key-before-value Map replacement operation. The direct backend consumes the
  same MIR contract, and dedicated runtime parity covers eager ordering,
  nesting, deduplication, replacement, Queue receive, and `try` cleanup.
  Compiler analysis, the language server, and the bundled extension expose
  checked result types and progressively scoped completion, hover, and exact
  target definitions without leaking targets after the expression.

  Integration exposed an imported-module defect: MIR correctly looked for
  comprehension metadata in the defining module namespace, but namespace
  export omitted that metadata. Export now carries owner-qualified
  comprehension records and qualifies nominal result and clause-binding
  types; an imported public-helper regression runs as `2\n6` on both
  backends. ADR-0039, the normative Manual, Learn/tutorial material, indexes,
  maintained example, editor guidance, and source-hash reference inventory
  are updated with the same eager owned contract.

  The final independent audit found a second metadata defect before commit:
  accepted comprehensions in function-parameter and class-field defaults
  passed checking but panicked during MIR lowering. Failing semantic and
  MIR/direct regressions now pin both positions. Field-default metadata is
  retained, hidden default lowerers carry the lexical owner, and lookup
  resolves the owner-qualified record in the defining module.

  The first exact clean full-CI replay at `c7170b5` passed every behavior,
  forced-backend parity, LSP, extension, reference, documentation, audit,
  warning-denied Clippy, and hygiene stage before the frozen compiler-
  coverage check. Its initial report reached 96.01% lines, 96.90% functions,
  and 94.40% regions. The retained log is
  `/private/tmp/aurora-comprehension-ci-c7170b5.log`, SHA-256
  `f4e8bb8fe140277ce5a9362389fe28fe71a6fb29dd334d29156548b457c4036d`.
  Per the standing rule, that is a coverage-only closure rather than an
  escalation or permission to start Phase 7.2.

  Two rounds of behavior-focused coverage work pin parser spans and exact
  diagnostics, nested default dependencies, contextual result mismatches,
  lambda captures and target shadowing, every supported iterable family,
  owner-qualified defaults, and MIR/direct ownership parity. The first round
  reached 81,690/84,978 lines (96.13%), 5,405/5,577 functions (96.92%), and
  119,105/125,951 regions (94.56%). The second reached 81,734/84,979 lines
  (96.18%), 5,412/5,581 functions (96.97%), and 119,176/125,954 regions
  (94.61865%): the displayed region value rounded to 94.62%, but the exact
  fraction remained microscopically below the frozen 94.62% floor.

  Coverage audits also found and fixed three observable completion defects.
  A target was hidden immediately after its comprehension `if`; raw source
  scanning then let `if` in comments displace the keyword and compared byte
  columns with UTF-16 LSP positions; and a multiline comprehension used as a
  function's final statement fell outside function scope because statement
  extents ignored contained multiline expressions. Exact regressions now
  cover comments, non-BMP Unicode, f-string comprehensions, final multiline
  assignments, returns, assertions, calls, and nested blocks.

  Focused verification is green: 14/14 comprehension compiler unit tests,
  60/60 parser tests plus parse fixtures and the retired Python hint,
  check-pass/check-fail fixtures, imported nominal-metadata MIR and dual-
  backend runtime regressions, both main and `try` runtime fixtures on MIR and
  direct, the dedicated three-test CLI parity matrix, 91/91 analysis tests,
  99/99 LSP tests at 100% coverage, 17/17 extension tests, reference integrity
  (36 pages, 258 blocks, 9 reference tests, 59 integrity tests, and all 683
  migration manifests), the docs build, and formatting. The latest complete
  instrumented compiler-library replay passed 1,416/1,416 and the process
  integration suite passed 5/5; the new default-expression semantic,
  run-pass-fixture, and MIR/direct regressions are green.

  No synthetic coverage test or exclusion was added. The settled full-access
  replay after the completion fixes passed every test at 81,766/85,015 lines
  (96.178321%), 5,410/5,579 functions (96.970783%), and
  119,241/126,026 regions (94.616190%); only 2 covered lines and 5 covered
  regions remained. Its log is
  `/private/tmp/aurora-comprehension-coverage-settled-full-access.log`,
  SHA-256
  `087286b9d38f3da7b1d72e616fb401e1849882ea3f02065243631480fb857fd0`.
  A final observable regression now pins function-local completion inside a
  multiline indexed assignment used as the final statement, covering the
  indexed-target extent path. The only other new uncovered path is the
  defensive no-filter-token fallback: a checked comprehension filter can
  exist only after the parser consumes `if`, so exercising it would require a
  synthetic AST/source mismatch. It remains deliberately unforced and is the
  justified-invariant list for this closure. The definitive full-access
  coverage replay is green: 81,768/85,015 lines (96.180674%),
  5,410/5,579 functions (96.970783%), and 119,248/126,026 regions
  (94.621745%), with 324/324 CLI and 1,416/1,416 compiler-library tests plus
  every integration target passing. The exact log is
  `/private/tmp/aurora-comprehension-coverage-final-full-access.log`, SHA-256
  `bd4ac540e1b20e52925c885d4b23611cd9de2c56661538810b0a85379198d77e`.
  The coverage/completion closure is committed at `e8c7af1`. Its exact clean
  full-CI replay passed the 54-test benchmark harness, 324 CLI tests, 1,416
  compiler-library tests and all integration targets, 697.85 seconds of
  forced MIR/direct parity, 99 LSP tests, and 17 extension tests. The only red
  stage was again the coverage ratchet: scheduling chose the submitter-side
  cleanup of a blocking-I/O admission deadline rather than the worker-side
  cleanup in `runtime_value.rs`, leaving one otherwise reachable line
  unexecuted. The clean totals were 81,767/85,015 lines (96.179498%),
  5,410/5,579 functions (96.970783%), and 119,247/126,026 regions
  (94.620951%). The retained log is
  `/private/tmp/aurora-comprehension-ci-e8c7af1.log`, SHA-256
  `5f049f2aa5def066c698fbd1122061cb4c598d55609e29236777dd4b3273583e`.

  No runtime bug exists: the mutex linearizes either correct cleanup path.
  A deterministic ADR-0035 unit regression now proves the full observable
  contract when a slot opens behind an expired FIFO head: the expired job
  times out and never executes, the next live waiter is accepted into the
  released slot, both completion signals close exactly once, and no waiter or
  capacity leaks. The focused test, formatting, diff check, and warning-denied
  production Clippy pass.

  The exact clean full-CI replay at `5609d74` is green end to end: 54
  benchmark-harness tests, 324 CLI tests in 733.47 seconds, 1,417 compiler-
  library tests in 377.84 seconds plus every integration target, the
  683.02-second forced MIR/direct fixture matrix, 99 LSP tests, and 17
  extension tests. Compiler coverage is 81,768/85,015 lines
  (96.180673999%), 5,410/5,579 functions (96.970783294%), and
  119,248/126,026 regions (94.621744719%), above the frozen
  `96.18/96.97/94.62` floors. LSP coverage remains 937/937 lines, 49/49
  functions, and 251/251 branches. Reference integrity covers 36 pages, 258
  fenced blocks, 125 verified blocks, 9 reference tests, 59 integrity tests,
  and all 683 migration manifests. Docs, npm audit, the allowed
  `rustls-pemfile` RustSec warning, warning-denied Clippy, and hygiene pass.
  The retained CI log is
  `/private/tmp/aurora-comprehension-ci-5609d74.log`, SHA-256
  `878710a6d88a79e9a0ae0993edbb4f8a2fe9dc4e551fb7f78d1db23255bc56c1`.
  The detached proof worktree is clean. No synthetic coverage test or
  exclusion was added; the sole justified defensive comprehension invariant
  remains the unreachable no-filter-token fallback described above.

  Phase 7.1 is signed off. Phase 7.2 owned Vec/String slicing is implemented
  across the compiler, both backends, editor tooling, fixtures, examples, and
  the reference. All four one-colon forms produce fresh owned values. Written
  endpoints are exact `int32`, omitted endpoints carry explicit presence
  flags, negative bounds normalize once without clamping, and invalid or
  reversed bounds use `AU4003`. String slicing uses Unicode-scalar positions
  in O(n); Vec slicing clones only the selected clone-safe elements while
  retaining the source. Steps and slice assignment use the ratified `AU2005`
  guidance, and String integer indexing remains unavailable.

  Independent audit found and closed three observable gaps. Completion after
  a call-based slice receiver lost its callee, and a `]` inside an endpoint
  string corrupted raw bracket matching; the receiver scanner is now
  delimiter-stack and string aware, with compiler, LSP, and extension
  regressions. The Manual conformance row claimed executable slice evidence
  while its executable Collections block did not slice; that source-hash-
  pinned block now runs Vec and Unicode String slices. A generic constructor
  could form `Vec[consuming closure]`, after which slicing shared the
  single-use closure environment between source and result; structural
  clone-safety now rejects direct or nested capturing closure environments
  with `AU3007`.

  Focused verification is green: 19 slice compiler-library tests, both
  forced-MIR/direct CLI parity tests, all 9 fixture gates, 94 compiler-analysis
  tests, 100 language-server tests, 18 bundled-extension tests, the exact
  maintained slice example, warning-denied compiler/CLI Clippy, formatting,
  and diff hygiene. Reference integrity passes over 36 Manual pages, 258
  fenced blocks, 125 verified blocks, 9 reference tests, 59 integrity tests,
  and all 683 migration manifests; the docs build passes. Boundary fixtures
  now pin valid `-len`, negative-end underflow, String integer-index
  rejection, generic clone-safety specialization, and retained-base
  consumption. No synthetic coverage test or exclusion has been added.

  The exact clean full-CI replay at `1903aae` is green end to end: 54
  benchmark-harness tests, 326 CLI tests, 1,436 compiler-library tests plus
  every integration target, 725.84 seconds of forced MIR/direct parity, 100
  language-server tests, and 18 extension tests. Compiler coverage is
  82,477/85,734 lines (96.201040427%), 5,448/5,617 functions
  (96.991276482%), and 120,411/127,229 regions (94.641158855%), above the
  frozen `96.18/96.97/94.62` floors. LSP coverage remains 100%. Reference,
  docs, npm and Rust audits, warning-denied Clippy, and hygiene pass. The
  retained log is `/private/tmp/aurora-slice-ci-1903aae.log`, SHA-256
  `a3088d808902694863e7109be4b518d8f3f1d114d9fc4a435570d4ecdef770a0`.
  The detached proof worktree is clean. No synthetic coverage test or
  exclusion was added.

  Phase 7.2 is signed off. Phase 7.3 contiguous arrays, arithmetic modes,
  native kernels, editor/reference material, and the controlled benchmark
  harness are implemented on the working tree. The converged focused proof
  passes 29 Array tests, 2 scalar integer-mode tests, all 9 fixture categories,
  4 forced MIR/direct Array matrices, fixed-width parity, 2 exported native
  ABI tests covering all four dtypes, 10 benchmark-harness tests, 10
  reference-integrity tests, the complete reference gate, 101 LSP tests, 19
  extension tests, and the docs build.

  Two independent audits found and closed shared-operand Array snapshots,
  infallible Array and nested-container copies, wrong-rank `get` behavior,
  incomplete dtype/shape/native coverage, `from_vec` diagnostic precedence,
  recursive equality containment (including generics and trait dispatch),
  the incomplete diagnostic registry, and benchmark provenance/quiet-host
  classification gaps. The root rerun also removed one obsolete
  source-unreachable `Set[Array]` runtime test after the recursive equality
  rule correctly rejected it. `cargo clean` removed 72.3 GiB of disposable
  build artifacts before the final focused rebuild.

  The implementation checkpoint is `0511adf`. Its clean detached contractual
  11-pair run on the post-reboot Mac14,9 M2 Pro host measured median
  one-million-element `float64` operations of `1.142461 ms` for Aurora add
  versus `0.251602 ms` for NumPy 2.0.2, and `1.150392 ms` for Aurora sum
  versus `0.174065 ms` for NumPy. The ratios of medians are `4.540751×` and
  `6.608975×`; these are exact-workload measurements, not portable claims.
  The raw/summary evidence hashes are `f51b9799…` / `f6fc84c1…`. Release
  disassembly showed scalar float kernels, so no float-SIMD claim is made.

  The aggregate compiler-coverage proof is green after 334 instrumented CLI
  tests, 1,498 compiler-library tests, and every integration target. Coverage
  is 86,645/89,983 lines (96.290410411%), 5,704/5,866 functions
  (97.238322537%), and 126,842/134,034 regions (94.634197293%), above all
  frozen floors. The closure found and fixed specialized Array analysis
  inference, builtin associated-call MIR result inference, `None`
  impl-parameter inference, typed scalar-on-left Array MIR metadata,
  clean-target runtime-archive resolution in CLI installed/cache tests, and
  cancellation precedence for empty task-group Queue iteration. No synthetic
  coverage test or exclusion was added; genuine host-OOM cleanup and
  compiler-enforced Array/checked-MIR invariants remain deliberately
  unforced. The retained log and JSON report have SHA-256
  `99359fa3f8da…` and `246765c9ffff…`.

  Phase 7.3 is signed off at coverage-closure commit `465d0a0`. Its exact
  detached full-CI replay passed 54 scalable-runtime and 10 numeric-Array
  harness tests, 334 CLI tests in 474.09 seconds, 1,498 compiler-library
  tests in 184.85 seconds plus every integration target, the complete forced
  MIR/direct matrix in 764.95 seconds, 101 language-server tests, 19
  extension tests, compiler and 100% LSP coverage, reference integrity, docs,
  audits, warning-denied Clippy, and hygiene. Compiler coverage is
  86,645/89,983 lines (96.290410411%), 5,704/5,866 functions
  (97.238322537%), and 126,842/134,034 regions (94.634197293%). The retained
  log is `/private/tmp/aurora-array-ci-465d0a0.log`, SHA-256
  `9eb63c28c882c418a87470ea6fe348b3ea76b03652bee41626465cc035966b08`.
  The detached proof tree was clean and its 11 GiB build output was removed.

  The Part 3 fresh-eyes corpus is complete. Thirty new programs were written
  from the maintained reader documentation without consulting fixtures or
  examples; all 30 pass `check` and `fmt --check`, and all 60 forced MIR/direct
  executions pass with byte-identical program stdout. The corpus found one
  compiler defect: contextual `int16` operands could panic in MIR wrapping
  and saturating methods. The test-first repair reapplies the checked receiver
  width and returns controlled `AU4001` on invariant failure; all six `int16`
  boundary methods now have parity coverage. The corpus also closed the
  missing String-ordering documentation and corrected cold native progress
  from the misleading `rebuilding native runtime` to `building native
  program`. Cache-key/MIR determinism is sound; the apparent repeat was 30
  distinct cold programs plus concurrent Cargo runtime-archive SHA changes.
  Focused CLI regressions, reference integrity, docs, formatting, the exact
  production Clippy gate, and scoped diff hygiene pass.

  The consolidated performance harness is committed at `18c45ac`; all 54
  scalable-runtime, 10 Array, and 23 release-performance harness tests pass.
  Its clean detached post-reboot run is contractual with 11/11 pairs, empty
  quiet-host inventories, unchanged inputs after timing, and Xcode CPython
  3.9.6 on the Mac14,9 M2 Pro host. Primary medians are `93.875250 ms` versus
  `158.491666 ms` for naive `fib(30)`, `101.743042 ms` versus `51.950667 ms`
  for 10,000 tasks, `104.505375 ms` versus `108.605459 ms` for 20-client TCP
  fan-out, `429.291292 ms` versus `520.447791 ms` for the retrying worker,
  and whole-process V6 `36.620333 ms` / `13.724042 ms` versus CPython
  `321.096625 ms`. Separately qualified one-million-element `float64` Array
  medians remain Aurora/NumPy `1.142461/0.251602 ms` for add and
  `1.150392/0.174065 ms` for sum. The new raw/summary SHA-256 values are
  `06cc1223…` / `4490e0d1…`.

  The claims and positioning audit is complete. The root README and new
  `docs/positioning.md` use the evidence-bounded agent-control-plane wedge,
  distinguish ownership determinism from scheduling, remove the unsupported
  Rust-equivalence claim, and publish only the qualified post-reboot
  measurements. All product manifests and locks now report `0.2.0`;
  maintained Manual, Learn, tutorial, support, and changelog release wording
  is synchronized; and rendered Manual pages carry the release version plus
  an injected exact implementation commit.

  Release packaging is prepared but not published. Manual dispatch defaults
  to build-only, separates source from release identity, validates archive
  names, and refuses `publish=true` unless the release tag resolves to the
  checked-out source commit. Packaged CLI smoke runs from copied release
  examples outside the checkout with Cargo unavailable, a fresh isolated
  native cache, exact `aura 0.2.0`, basic-output, and retry-worker-output
  checks, bounded owned process groups, and descendant cleanup. Nine focused
  release-packaging tests plus the metadata and release-stamp suites pass.

  The release-preparation tree is committed at `b6230af`. Its first exact
  final compiler replay passed all 334 CLI and 1,498 compiler-library tests
  plus every integration target at 86,650/90,002 lines (96.275638%),
  5,706/5,870 functions (97.206133%), and 126,854/134,075 regions
  (94.614208%). Only the frozen 94.62% region floor was red. Per the standing
  coverage-only rule, grouped and tuple lambda-type diagnostics plus the
  generic treatment of slice and literal lambda bodies now pin observable
  parser behavior. The exact clean replay at `b2fdfdc` covers eight more
  regions and passes all 334 CLI tests, 1,498 compiler-library tests, and
  every integration target at 86,655/90,002 lines (96.28119375124997%),
  5,706/5,870 functions (97.206132879046%), and 126,862/134,075 regions
  (94.62017527503264%). Its log/JSON SHA-256 values are
  `61bb557e…`/`9c199436…`. No synthetic test or exclusion was added. The
  single final downward-truncated re-ratchet is now
  `96.28/97.20/94.62`.

  Batch 6 is complete. The one-time final re-ratchet is committed at
  `003ca88`. Its exact clean full CI is green across behavior, 772.00 seconds
  of forced backend parity, 101 LSP and 19 extension tests, compiler and 100%
  LSP coverage, reference, docs, audits, warning-denied Clippy, and hygiene.
  The final CI log/coverage JSON SHA-256 values are
  `a111b1e4…`/`7a8ddfb2…`; the final replay covered
  86,655/90,002 lines, 5,706/5,870 functions, and 126,863/134,075 regions.

  The annotated local `v0.2.0-preview` tag object is `093ef98e…` and peels to
  `003ca885…`. All three supported CLI archives were built from that clean
  tag: native macOS arm64, macOS x86_64 under Rosetta, and Linux x86_64 in an
  Ubuntu 24.04 amd64 container. Each passed architecture/layout checks plus
  installed cold-cache smoke outside the checkout with Cargo unavailable.
  The tag-built VSIX and commit-stamped docs archive also pass integrity and
  content checks. The checksum manifest is under
  `release/v0.2.0-preview-003ca8850207/`.

  The single final report is
  `work/2026-07-31-batch6-final-report.md`. No commit or tag was pushed and no
  release was published. The next step is the user's hosted-runner
  verification and publish decision.
- Work notes: `work/2026-07-30-batch6-phase7-release.md`,
  `work/2026-07-31-batch6-fresh-eyes-corpus.md`, and
  `work/2026-07-31-batch6-consolidated-benchmarks.md`,
  `work/2026-07-31-batch6-final-coverage-closure.md`, and
  `work/2026-07-31-batch6-final-report.md`.
- Standing rules: strict B6.0 then Phase 7 sequence; test-first changes;
  reference pages land with each feature; behavior-focused coverage only;
  post-reboot provenance for release performance; user-owned
  `personal/file_ops.au` and the untracked ADR-0022 draft remain outside
  Batch 6; no push and no publication.

## Batch 5 of 6 (completed)

- Authorized target: close B5.0-a through B5.0-f before Phase 6, then implement
  capture-free function values, the callable-powered standard-library
  additions, value-capturing expression lambdas, manifest-gated FFI v0, and a
  proposal-only loan/view ADR. Stop at the Batch 5 checkpoint without
  beginning Phase 7 or release work.
- Entry state: Batch 4 is accepted at settled commit `4c9d9a2`. ADR-0032,
  ADR-0033, and ADR-0036 are accepted by the Batch 4 checkpoint ruling.
  ADR-0034 is Accepted after B5.0-b closed and passed independent audit;
  ADR-0035 is Accepted after B5.0-c passed repeated default-parallel runs.
  Compiler coverage floors remain frozen at
  `96.13/96.90/94.46` until the single checkpoint re-ratchet.
- Current stage: B5.0 is complete and fully gated in seven isolated commits.
  Reachability-based TaskGroup joins retain reachable
  producer/consumer work under artificial CPU load and still cancel true
  deadlocks; queue-iteration producer lifetime remains distinct from general
  handle reachability. Nested select payload typing, default-parallel
  blocking-pool watchdogs, the Linux nightly TSan scheduler job, schema-4 V6
  startup/loop reporting, `aura build` wait progress, MIR contention
  documentation, and diagnostic wording are complete. The exact isolated
  `npm run ci` gate passes at `14f2b8b`: 308 CLI tests, 1,157 compiler tests,
  forced MIR/direct parity, 90 LSP tests, 13 extension tests, both coverage
  gates, reference integrity, docs, audits, warning-denied Clippy, and hygiene.
  B5.0 compiler coverage is 71,457/74,328 lines (96.137391%), 4,800/4,953
  functions (96.910963%), and 104,919/111,056 regions (94.473959%), above the
  frozen `96.13/96.90/94.46` floors. No synthetic coverage test or exclusion
  was added. B5.0 is closed.

  Phase 6.1 capture-free function values are implemented across parser, AST,
  static semantics, generic specialization, callable-contract flow, MIR,
  direct native ABI/runtime, TaskGroup targets, analysis/LSP, fixtures,
  examples, tutorials, and the normative Manual. Concrete inferred function
  values preserve names and defaults; written structural types and mutable
  storage intentionally erase them. Bare/`mut`/`own` capabilities retain
  shared access, mutable writeback, and transfer semantics on indirect calls.
  Method values remain out of scope with teaching diagnostics. The first exact
  instrumented replay passed 317/317 CLI tests, 1,220/1,220 compiler tests,
  all fixtures and integration targets. Its behavior-focused function-gap
  closure adds a public invalid-UTF-8/sorted-directory regression and an
  `i64::MAX` native Set boundary pin, while redundant or unreachable compiler
  closure boundaries use equivalent explicit control flow. The final exact
  compiler gate passes 317/317 CLI tests and 1,221/1,221 compiler tests at
  74,018/76,980 lines (96.15%), 4,975/5,127 functions (97.04%), and
  108,683/114,967 regions (94.53%), above the frozen
  `96.13/96.90/94.46` floors. No synthetic coverage test or exclusion has
  been added. The full repository gate is green through formatting, all Rust
  and forced-backend tests, LSP and extension tests, both coverage gates,
  reference integrity, docs, audits, and warning-denied Clippy. The final
  global hygiene command reports only whitespace in the excluded user-owned
  `personal/file_ops.au`; the complete Phase 6.1 diff and every remaining
  hygiene rule pass independently. The isolated Phase 6.1 commit is now the
  settled `8a6dbd9` stage.

  Phase 6.2 callable-powered standard-library work is complete. The maintained
  reference, Learn/tutorial track, README indexes, source-hash-pinned Manual
  examples, `examples/collections/vec_algorithms.au`, and
  `examples/agents/retry_with_backoff.au` now describe stable mutable
  `sort`/`sort_by`, eager shared `map`/clone-producing `filter`, exact shared
  callback capabilities, and `control.retry` attempt/backoff/final-error/trap/
  cancellation semantics. The full gate passed 49 benchmark checks, 318 CLI
  tests, 6 retry integration tests, 1,231 compiler tests, forced-backend
  parity, 92 LSP tests, 13 extension tests, reference integrity, docs, audits,
  Clippy, and all maintained hygiene checks. Compiler coverage is
  75,389/78,414 lines (96.14%), 5,019/5,176 functions (96.97%), and
  110,433/116,803 regions (94.55%); LSP coverage remains 100% in every metric.
  No synthetic coverage test or exclusion was added. The global hygiene
  command reports only the excluded user-owned `personal/file_ops.au`.

  Phase 6.3 lambda and closure implementation is complete and fully gated.
  Provisional ADR-0037, the
  source-hash-pinned Closure Manual page, cross-reference/Learn/tutorial/example
  updates, compiler-backed lambda scope/hover/definition/completion, and VS
  Code grammar/snippet support are implemented. Focused compiler-analysis,
  LSP, recovery, extension, reference-integrity, and both-backend maintained
  example checks pass. The explicit Phase 6.3 closure-union boundary now
  rejects conditional/`match` merging of distinct capturing closures with a
  teaching AU2002 diagnostic, while branch-local creation/calls, same-site
  distinct environments, nested capture, and never-called cleanup pass on MIR
  and direct. The combined semantic, ownership, Transfer, backend, fixture, and
  exact instrumented suites are green: 319 CLI tests, 6 retry tests, 2 closure
  acceptance tests, 1,306 compiler tests, and every remaining integration
  target pass. Compiler coverage is 77,482/80,598 lines (96.133899%),
  5,135/5,298 functions (96.923367%), and 113,378/119,923 regions
  (94.542331%), above the frozen `96.13/96.90/94.46` floors. Coverage closure
  used only observable semantic, diagnostic, runtime, cleanup, and parity
  assertions; no synthetic test, production coverage edit, or exclusion was
  added. The first full-CI replay then identified six remaining 15-second
  outer process watchdogs as load-sensitive under default-parallel direct
  execution; every case passes focused, and the isolated cross-join case took
  17.41 seconds. Those six test-only watchdogs now use the existing 30-second
  load-tolerant margin without changing semantic timings or assertions. The
  corrected full repository replay passes formatting, 49 benchmark checks,
  all default-parallel Rust tests, the forced MIR/direct parity matrix, 94 LSP
  tests, 14 extension tests, both coverage gates, reference integrity across
  all 683 historical capability-migration entries, docs, dependency audits,
  and warning-denied Clippy. LSP coverage remains 100% in every metric. The
  global hygiene command reports only the excluded user-owned
  `personal/file_ops.au`; the staged Phase 6.3 tree passes whitespace checks
  and every other hygiene invariant independently. The isolated Phase 6.3
  commit is settled as `e1feb04`.

  Phase 6.4 FFI v0 implementation and final-audit hardening are complete.
  Its provisional surface uses explicit-result `extern "C" def`
  declarations, `extern "C" opaque class` handles, build-wide
  `[package] allow_ffi = true`, and an exact root `[ffi] dependencies`
  report for direct and transitive FFI-enabled dependencies. The frontend,
  canonical nominal semantics, shared libffi engine, MIR/direct backends,
  opaque runtime values, manifest policy, analysis/LSP, extension, reference,
  tutorial, and maintained `ffi_getpid` package are integrated. The final
  audit closed basename-based opaque-type confusion, undefined opaque
  equality/address operations, public raw-checker authorization bypasses,
  forged-FFI execution through safe public arbitrary-MIR APIs, an optional
  extern-result parser mismatch, fallback extern-name spans, and incomplete
  TextMate scopes. Public arbitrary-MIR runners now reject extern targets;
  authorized path APIs, embedded MIR, and `aura test` use crate-private
  trusted execution after package validation. Focused verification passes 58
  FFI compiler tests, 12 frontend/engine tests, all four CLI acceptance
  tests, 15 public-surface tests, focused LSP/extension/reference/docs gates,
  production Clippy, formatting, and whitespace checks. The first final clean
  replay passed every behavior target and reached 80,437/83,647 lines
  (96.162444558681%) and 117,301/123,988 regions (94.606736135755%), but
  5,342/5,513 functions (96.898240522402%) was exactly one function below the
  unrounded 96.90% floor. Observable import, MIR, object-lowering,
  fixed-width-boundary, and direct process-capture tests close that final gap;
  an instrumented proof reaches 80,453/83,647 lines (96.181572560881%),
  5,346/5,513 functions (96.970796299655%), and 117,329/123,988 regions
  (94.629318966352%). No synthetic test, production coverage edit, or
  exclusion was added. The clean canonical full-CI replay passes 49 benchmark
  checks, 320 CLI tests, 6 retry tests, 4 FFI acceptance tests, 2 closure
  acceptance tests, the 712.40-second forced MIR/direct parity matrix, 1,385
  compiler tests, all remaining Rust integration targets, 97 LSP tests, 15
  extension tests, executable reference integrity, the documentation build,
  both dependency audits, and warning-denied Clippy. LSP coverage remains
  exactly 100% at 937/937 lines, 49/49 functions, and 251/251 branches.
  Canonical compiler coverage is 80,452/83,647 lines
  (96.18037706074335%), 5,346/5,513 functions (96.97079629965536%), and
  117,328/123,988 regions (94.62851243668743%), above the frozen floors.
  Global hygiene reports only whitespace in the excluded user-owned
  `personal/file_ops.au`; the Phase 6.4 diff and every other hygiene rule pass
  independently. Obsolete coverage artifacts were cleaned at the
  disk-hygiene threshold before the replay.

  Phase 6.5 is complete at its proposal-only boundary. Proposed,
  explicitly-unimplemented ADR-0038 defines place-based shared/mutable views,
  one-origin returned-view contracts, inferred last-use regions, exclusivity
  and escape rules, explicit in-loan lambda capture lists, mutable-repeatable
  closure calls, non-Transfer/task containment, typed MIR loan operations,
  stable backend storage, immediate write-through, and a unified exit-action
  model. It preserves current ADR-0009 containment and ADR-0037 by-value
  capture until implementation, does not revive `borrow` or return labels,
  keeps proposed syntax out of the normative Manual, and recommends Aurora
  0.3 rather than 0.2. No compiler or tooling implementation was added. The
  final checkpoint gate is green through formatting, 49 benchmark-harness
  tests, all Rust targets (320 CLI, 1,385 compiler, 6 retry, 4 FFI acceptance,
  and 2 closure acceptance tests), forced MIR/direct parity, 97 LSP tests, 15
  extension tests, both coverage gates, executable reference integrity, docs,
  audits, and warning-denied Clippy. LSP coverage is 100% at 937/937 lines,
  49/49 functions, and 251/251 branches. Final compiler coverage is
  80,453/83,647 lines (96.18157256088085%), 5,346/5,513 functions
  (96.97079629965536%), and 117,329/123,988 regions
  (94.62931896635159%). The one-time downward-truncated coverage floors are
  now `96.18/96.97/94.62`. No synthetic coverage test, production
  coverage-only edit, or exclusion was added. The checkpoint report is
  `work/2026-07-30-batch5-checkpoint.md`; ADR-0037 remains Provisional pending
  the next authoritative ruling, and ADR-0038 remains Proposed and
  unimplemented with Aurora 0.3 recommended. Phase 7 and release work have
  not started. Batch 5 is complete.
- Standing rules: test-first implementation; behavior-focused coverage only;
  reference pages land with each new language surface; each Phase 6 stage is a
  separately gated commit family; user-owned `personal/file_ops.au` and the
  untracked ADR-0022 draft remain outside Batch 5 changes.

## Batch 4 of 6 (completed)

- Authorized target: close B4.0-a through B4.0-d, then implement Phase 5's
  scalable runtime in the ratified strict order: reactor, public
  `yield_now()`, compiler safepoints, stack diet, scheduler soundness,
  structural Transfer rules, pinned-worker multicore, typed select,
  configurable blocking pool, and native structured frames. Stop at the Batch
  4 checkpoint without beginning Phase 6.
- Entry state: Batch 3 is accepted and committed at `1c249ab`. The Batch 4
  worktree opened from that clean checkpoint with compiler coverage floors
  frozen at `96.13/96.89/94.35`; see
  `work/2026-07-27-batch4-scalable-runtime.md`.
- Current stage: Phase 5.10 native structured frames is complete through
  observable coverage-closure commit `181204b`, after provisional ADR-0036
  landed independently at `ad6bef6`. The compiler diagnostic model, MIR
  capture, native task-local call stacks and ancestry, codegen/runtime ABI,
  two-pipe direct JSON transport, analysis/LSP forwarding, and maintained
  documentation are implemented. Both diagnostic-note parity masks are
  removed, and all 53 maintained run-fail oracles pin their full Aurora call
  chains. Three independently found transport defects are fixed and
  regression-tested: post-launch automatic fallback, descendant
  descriptor/environment leakage, and child human output after a signalled
  record failure.
  The exact-clean `181204b` CI is green: 45 benchmark-runner tests, 300 CLI
  tests, 1,150 compiler-library tests, the serialized forced-backend parity
  matrix in 623.99 seconds, 90 LSP tests, 13 extension tests, both coverage
  gates, reference integrity, docs, audits, warning-denied Clippy, formatting,
  and hygiene. Its log SHA-256 is
  `0776403c16bd356cb46d42b1e3dcc19c0c09a0ebf29be0e0cf2e405f6fa6c910`;
  the coverage JSON SHA-256 is
  `e66a3db6c7f94f5cd2ea966c19717538b646ea6c001d9fa873b03bf44f219ddd`.
  Final compiler coverage is 71,153/74,016 lines (96.131917%),
  4,757/4,909 functions (96.903646%), and 104,478/110,598 regions
  (94.466446%). The one-time Batch 4 re-ratchet is complete at the
  downward-truncated `96.13/96.90/94.46` floors. LSP coverage remains 100%:
  897/897 statements and lines, 245/245 branches, and 49/49 functions. No
  synthetic coverage test or exclusion was added.
  The clean contractual report at `181204b` uses release `aura` SHA-256
  `50503389792f7f86efb8f021f983a3917855bad82e4fbc90b99414695331142a`;
  report SHA-256
  `8ba448a06a8efb505af723ed00b8248fc1aa44ed270b46df5c15d74ecb9bd986`.
  The 10,000-sleeper peak is 207,798,272 bytes; standalone timers pass at
  6 ms arm span and 1 ms p99; idle CPU is 0.001675461%; starvation is 14 ms;
  and all seven multicore pairs pass at a 1.039673x paired median ratio and
  396.73% median four-task CPU. The massive-run peaks are 1,170,735,104,
  1,921,531,904, and 2,001,305,600 bytes, while all timer checks pass at
  3 ms arm span and 2 ms p99. The raw 1.5 GiB RSS ceiling is therefore
  recorded under the ratified escape hatch: 101,000 stackful children on this
  16 KiB-page host have a one-resident-page floor of 1,654,784,000 bytes
  before metadata. The bounded 100,000-sleeper claim is withdrawn; all other
  contractual gates pass.
  Phase 5.10 implementation and benchmark/coverage evidence are settled.
  Checkpoint documentation is committed at `77c999d`; exact-clean
  settled-tree CI passed on that commit. Phase 6 has not started.
  Earlier B4.0 implementation and its exact repository gates are complete.
  Cross-process runtime-identity and per-content-key locks give
  concurrent cold direct runs one builder plus verified consumers without
  blocking established warm hits. Human mode flushes the exact wait/rebuild
  notices before the long operation; JSON mode provisionally buffers those
  notices to preserve one structured stderr document and retains them with the
  direct failure when `auto` falls back to MIR. Installed immutable runtimes
  remain able to build with caching disabled or unavailable.
  Capability diagnostic polish is committed at `4f0461e`, and suite-count
  precision is committed at `5cb4476`.
- B4.0 verification so far: all five `native_run_cache_*` tests, the full
  274-test CLI integration suite, and the complete Rust workspace pass under
  default parallelism. The
  deterministic four-process regression proves one rebuild, four successful
  results, one published entry, and a later verified hit with both `CC` and
  `CARGO` unavailable. Broad serialization has been removed from the ordinary
  Rust gate. The compiler-coverage gate retains a narrow single-threaded
  constraint after default-parallel instrumentation passed behavior but
  undercounted function coverage at 96.86%; the serialized run restored the
  stable pre-closure result to 4201/4336 functions (96.886531%) while
  retaining the 15 known LLVM profile-data warnings. Dedicated parity, stress,
  and sanitizer ordering also remains. Behavior-focused AU2999 and canonical
  generic-analysis tests then produced final exact coverage of 96.142124%
  lines, 96.909594% functions, and 94.360014% regions, clearing the frozen
  96.13/96.89/94.35 floors with no synthetic coverage test.
  The timed warm-hit regression uses an installed immutable runtime so
  parallel Cargo activity cannot change its runtime identity while it holds an
  exact key lock; production identity remains strict and content-derived. The
  exact final-tree `npm run ci` is green across format, default-parallel Rust,
  the 529.82-second forced-backend matrix, all 79 LSP tests at 100% coverage,
  all 13 extension tests, compiler coverage, reference and stale-syntax
  integrity, docs, both audits, warning-denied Clippy, and hygiene. This
  checkpoint change lands B4.0-a/b and its behavior-focused coverage closure
  as one isolated commit family.
- Benchmark host: Mac14,9 Apple M2 Pro, 10 logical CPUs, 16 GiB RAM, macOS
  26.5.2 (25F84). Contractual measurements require the dedicated quiet-machine
  protocol and per-stage before/after evidence. B4.0 is committed at `665d540`,
  and the dedicated harness is committed at `850e906`. The contractual
  before-reactor baseline is complete from a clean tree with both process
  inventories empty: 10,000 sleepers pass at 189.641 MiB worst peak RSS; idle
  passes at 0.018886% worst CPU; all five timer runs fail the overlap gate at
  13–15 ms arm spans with diagnostic raw p99 overshoot of 8–10 ms; V6 medians
  are 32.734250 ms for int32 and 10.248625 ms for int64. Raw JSON and hashes are
  recorded in `work/2026-07-27-phase5-runtime-benchmarks.md`. No Phase 5.1
  runtime implementation edit preceded the baseline.
- Phase 5.1 reactor implementation: persistent `mio` descriptor
  registrations, a compacting versioned timer heap, durable keyed wake
  subscriptions, and direct Queue/task-completion/cancellation/blocking-pool
  wakeups now replace the rebuilt `pollfd` array and 1 ms scan. Every wait uses
  an epoch key and check-subscribe-recheck registration; losing sources and
  scheduler teardown remove all subscriptions. Nonblocking admission prevents
  a continuously yielding task from starving inbox, timer, or descriptor
  readiness. Reactor failures become scheduler diagnostics rather than false
  descriptor readiness.
- Phase 5.1 verification so far: 970 compiler library tests, all 22 reactor
  primitive tests, five adversarial scheduler models, the mixed-wakeup
  MIR/direct fixture, warning-denied product Clippy, reference integrity, docs
  build, and expanded fairness/cancellation/mixed scheduler stress are green.
  Audit regressions pin stale epochs, stale timer-heap compaction,
  transactional descriptor cleanup, source-subscription cleanup, wake
  precedence, and continuously-ready fairness. The accepted clean-tree
  benchmark at `1de9cf7` passes every reactor-stage gate: 204,128,256-byte
  worst sleeper RSS; 4-5 ms timer arm spans with 3-4 ms p99; and
  0.000012315% worst idle CPU. A corrected-workload replay against the
  pre-reactor binary measured 18 ms arm spans and 11-12 ms raw p99. Exact
  provenance and report hashes are recorded in
  `work/2026-07-27-phase5-runtime-benchmarks.md`. Frozen compiler coverage is
  green at 65,732/68,369 lines (96.142989%), 4,333/4,472 functions
  (96.891771%), and 97,052/102,827 regions (94.383771%), above the unchanged
  96.13/96.89/94.35 floors. No synthetic test or coverage exclusion was added;
  duplicated unreachable scheduler error closures were consolidated into the
  tested reactor diagnostic helper. LSP coverage remains 100%. Exact
  `npm run ci` is green: 275 CLI tests, 970 compiler library tests, forced
  backend parity, 79 LSP tests, 13 extension tests, both coverage gates,
  reference execution, docs, audits, warning-denied Clippy, and hygiene. The
  affected native-build and scheduler test watchdogs were widened only after
  isolated and CPU-saturated replays proved default-parallel cold compilation,
  rather than product deadlock, caused the earlier expirations. Phase 5.1 is
  committed through `df104fa`.
- Phase 5.2 `yield_now() -> None` is implemented through the existing
  ready-tail scheduler requeue on both backends, with a void direct ABI.
  Source diagnostics pin zero arguments and builtin-name reservation; the
  future-multicore-safe fairness fixture requires an already-runnable sibling
  to progress without specifying global task order. Focused Rust tests,
  fixtures, MIR/direct example execution, 80 LSP tests at 100% coverage, 13
  extension tests, reference integrity, and docs are green. The complete
  forced-backend matrix passed in 761.72 seconds and the contractual
  clean-tree benchmark passed all gates at `d22ae10`: 205,799,424-byte worst
  sleeper RSS; 4-9 ms timer arm spans with 2-5 ms p99; and 0.000020959% worst
  idle CPU. Exact report provenance is recorded in
  `work/2026-07-27-phase5-runtime-benchmarks.md`.
  Frozen compiler coverage passes without additional closure at
  65,767/68,407 lines (96.140746%), 4,335/4,474 functions (96.893160%), and
  97,103/102,880 regions (94.384720%). No synthetic test or exclusion was
  added. Exact full `npm run ci` is green with 275 CLI tests, 971 compiler
  library tests, forced MIR/direct parity, 80 LSP tests, 13 extension tests,
  both coverage gates, reference integrity, docs, audits, warning-denied
  Clippy, and hygiene.
- Phase 5.3 automatic loop safepoints are implemented on both backends. Every
  loop shape lowers through one explicit latch; MIR yields every eight latch
  traversals, while native code uses a 4,096-iteration unboxed fuel counter
  and statically elides checks for modules with no possible sibling task.
  Behavioral tests prove timer, Queue, and socket progress during a hot loop;
  structural tests pin `continue`/`break`, nested loops, mutable Vec writeback
  ordering, the void native yield ABI, and sequential-native elision. Focused
  gates are green: 277 CLI tests, 979 compiler tests, the full forced-backend
  parity matrix, 25 benchmark tests, reference integrity, docs, formatting,
  and hygiene. Frozen coverage is green at 65,842/68,478 lines (96.150589%),
  4,337/4,476 functions (96.894549%), and 97,258/103,032 regions (94.395916%)
  with no synthetic test or exclusion. The clean `a339c61` contractual
  benchmark passes all five gates: 204,193,792-byte worst sleeper RSS; 4 ms
  timer arm spans and 2 ms p99; 0.000011333% worst idle CPU; 18 ms worst
  starvation result; and a 16.793333 ms native int64 median, 23.377% faster
  than the accepted Phase 5.2 baseline. Exact full CI is green: 277 CLI tests,
  979 compiler tests, full forced-backend parity in 547.42 seconds, 80 LSP
  tests, 13 extension tests, both coverage gates, reference/docs, audits,
  warning-denied Clippy, and hygiene. Phase 5.3 is complete; Phase 5.4 stack
  diet is next.
- Phase 5.4 stack diet is complete through `f72fd2f`. The contractual
  pre-change report was
  captured from clean baseline commit `5af134a` at
  `/tmp/aurora-phase54-before.json` (SHA-256
  `405f3acb61126aed87ee6bebdb0d2abb3e98feef9f3992f6f0d42e32bffdfb2f`).
  The 10,000-sleeper control passes at 204,193,792 bytes worst whole-process
  peak RSS and 196,935,680 bytes worst incremental peak RSS. The new
  100,000-sleeper plus 1,000-timer gate is intentionally red before the diet:
  1,980,628,992 bytes worst whole-process peak RSS and 1,972,830,208 bytes
  incremental, above the 1.5 GiB limit, while its 4 ms arm span and 5 ms p99
  still pass. Existing controls also pass at a 5 ms timer arm span, 3 ms timer
  p99, 0.000019655072722165167% worst idle CPU, 12 ms worst starvation
  latency, and a 14.373750 ms native int64 median.
- The implementation now uses guarded 512 KiB default coroutine stacks.
  `TaskGroup.start_with_stack` and `start_soon_with_stack` provide explicit
  guarded requests from 256 KiB through 64 MiB; the 256 KiB floor is an opt-in
  for measured shallow work, not the default. Deep HTTP, rustls, and WebSocket
  host-library steps run through a dedicated bounded two-worker protocol
  service with 2 MiB worker stacks, while reactor readiness, deadlines,
  cancellation, and protocol-state ownership remain explicit. Dynamic
  `json.parse` runs through a separate two-worker, two-in-flight service with
  2 MiB stacks and admission before source cloning; iterative JSON conversion,
  writing, rendering, and canonical-value cloning avoid moving depth-bounded
  language work back onto the coroutine stack. The legacy `json.is_valid` and
  `json.parse_string_map` helpers remain bounded caller-side compatibility
  operations. Exact full `npm run ci` is green: 280 CLI tests, 1,007 compiler
  tests, the complete forced MIR/direct parity matrix in 543.05 seconds, 81
  LSP tests at 100% coverage, 13 extension tests, compiler coverage,
  reference/migration/docs, audits, warning-denied Clippy, and hygiene.
  Frozen compiler coverage passes at 67,159/69,851 lines (96.146082%),
  4,446/4,587 functions (96.926095%), and 99,186/105,100 regions
  (94.372978%), with no synthetic coverage test or exclusion. The clean
  `0dddb43` post-change benchmark passes the 10,000-sleeper, timer, idle,
  starvation, and V6 controls. Ten thousand parked sleepers use 205,389,824
  bytes worst whole-process and 197,836,800 bytes worst incremental RSS, an
  amortized 19,784-byte (19.32 KiB) upper bound per requested sleeper.
  The 100,000-sleeper plus 1,000-timer run passes 3 ms timer gates but reaches
  1,978,384,384 bytes worst RSS, so the explicit escape hatch applies: one
  16 KiB resident page for each of 101,000 stackful children already exceeds
  1.5 GiB before metadata. The massive-concurrency claim remains unavailable.
  Raw report `/private/tmp/aurora-phase54-after.json`, SHA-256
  `5245595a6675dba0cc1e39383dda505e50d7333cb59fbc3afea4c648fcca0ab4`.
- Stack evidence is scope-qualified: the complete compiled Aurora HTTP
  example, including MIR/direct language-execution frames, `SIGBUS`ed with an
  experimental 256 KiB global default and completed at 512 KiB. The isolated
  Rust runtime HTTP round trip now succeeds when only its protocol-calling
  children are forced to 256 KiB; that proves deep host frames are offloaded
  to protocol workers, not that 256 KiB is a safe whole-program default.
- Phase 5.5 scheduler soundness is complete in implementation commit
  `ea92897`. The raw
  `*mut LightweightTaskScheduler` and reconstructed `&mut *scheduler`
  nested-spawn path has been replaced by an owned FIFO request broker, leaving
  the scheduler driver as the only mutable scheduler owner. FIFO describes
  broker admission only; ready-task ordering remains unspecified. Guarded
  stack allocation and task-state construction happen synchronously before a
  nested start is published, so failure is immediate and enqueues nothing.
  The scheduler drains requests after each resume, after cleanup/unwind, and
  throughout teardown. Unbounded-wait state is now published atomically on
  `TaskState` after successful registration and cleared on disarm, avoiding
  shared inspection of scheduler internals.
- Phase 5.5 teardown work disarms waits, drains pending starts, retires all
  admitted and prepared tasks, publishes `Cancelled` completion, and wakes
  task/group/reactor observers. Pure Rust/MIR frames use force-unwind.
  Generated direct children and roots use stack reset plus exact-once release
  of scheduler-owned argument storage, claim flags, retained opaque values,
  and task-local direct-runtime state; unstarted direct tasks drop their entry
  closure and external state once. This abandonment fallback contains
  host/runtime state only. It does not run arbitrary Aurora cleanup code, so
  it is not a source-level cleanup guarantee.
- Phase 5.5 verification so far: the 1,017-test compiler library suite is
  green; focused scheduler and native-runtime tests cover synchronous
  preparation failure, nested immediate waits, wait publication, teardown
  cancellation/wakeup, pure-Rust unwind, direct child/root containment, and
  no double release. `scheduler_nested_spawns.au` passes the targeted CLI
  parity test on MIR and forced-direct backends. The hygiene gate was first
  proven red against the old aliases and now rejects reintroduction of either
  raw scheduler pointers or `&mut *scheduler` reconstruction.
- Phase 5.5 exact full CI is green on the settled implementation tree: 281 CLI
  tests, 1,017 compiler-library tests, the 547.91-second forced MIR/direct
  matrix, 81 language-server tests, 13 extension tests, reference integrity,
  documentation build, both audits, warning-denied Clippy, and hygiene.
  Frozen compiler coverage passes at 67,266/69,957 lines (96.153351%),
  4,454/4,596 functions (96.910357%), and 99,304/105,216 regions
  (94.381083%); LSP coverage remains 100%. No synthetic coverage test or
  justified exclusion was added.
- The clean contractual Phase 5.5 benchmark from `ea92897` passes the 10,000
  sleeper, timer, idle, and starvation gates. The 100,000-sleeper RSS gate
  remains the sole failure under the accepted Phase 5.4 escape hatch, while
  its timer arm-span and p99 controls pass. Full provenance, raw-report hash,
  and before/after measurements are recorded in
  `work/2026-07-27-phase5-runtime-benchmarks.md`. The soundness refactor shows
  no material performance regression and makes no new performance claim.
- Phase 5.6 structural Transfer and static single-consumer task-result
  enforcement has passed its complete implementation gate. The checker derives
  Transfer from fully resolved specialized types: copy values, `String`, and
  recursively transferable collections, tuples, classes, and enums pass;
  capability views, `random.Rng`, `TaskGroup`, and live host resources fail.
  `Queue[T]` and `Task[T]` handles are transferable independently of their
  payload, while Queue construction and send operations require a transferable
  payload. All four TaskGroup start surfaces check captured arguments and task
  results before scheduling and issue nested-path `AU3008` diagnostics.
- Static result repeatability is enforced at the same boundary. `Task[T]` is
  copyable only for copy results, Queue handles, and recursively repeatable
  Task handles. Observing a non-repeatable result consumes the Task binding;
  `wait_any` and `wait_all` consume the complete task vector. `AU3009` covers
  clone/container operations that would duplicate a result right, while the
  existing moved-value and shared-access diagnostics cover later use and
  borrowed consumption. MIR and direct lowering carry the repeatability bit
  into task creation, and both runtimes use an atomic one-winner claim as
  defense in depth for every observation surface.
- Phase 5.6 maintained surfaces now include provisional ADR-0033, amendments
  to ADR-0008 and ADR-0020, semantic/runtime architecture notes, the language
  manual and diagnostics, compiler-service/LSP expectations, and an extensive
  positive/negative fixture matrix for structural aggregates, generic
  specialization, Queue payloads, capability/host-resource leaves, repeated
  observations, aliases, branches, loops, container access, and both
  multi-wait helpers. Final review also made `Range` explicitly Transfer
  without making it Copy, and removed prose that prematurely called Queue/Task
  internals synchronized before the multicore implementation. Focused evidence
  is green for 9/9 compiler fixture
  harness tests, 19/19 call-metadata tests, 85/85 LSP tests at 100% coverage
  (895 statements and lines, 246 branches, 49 functions), 13/13 MIR
  `task_group_` tests plus four specialization/move tests, imported-class,
  associated-method, and native-object tests, CLI structural-Transfer
  MIR/direct parity, the single-observer JSON MIR/direct cleanup regression,
  direct TCP/Unix ownership smoke tests, reference integrity, and the docs
  build.
- Exact Phase 5.6 full CI is green: 282 CLI tests, 1,056 compiler-library
  tests, the 565.37-second forced MIR/direct matrix, 85 LSP tests at 100%
  coverage, 13 extension tests, both coverage gates, executable reference
  integrity, all 683 migration manifests, docs, audits, warning-denied Clippy,
  and hygiene. Frozen compiler coverage passes at 68,580/71,330 lines
  (96.144680%), 4,525/4,670 functions (96.895075%), and 101,189/107,171
  regions (94.418266%). New tests pin observable behavior; no synthetic
  coverage test or exclusion was added. Redundant checked-MIR and
  validated-type defensive branches were restructured into explicit
  invariants instead of receiving artificial tests.
- Phase 5.6 is complete at implementation commit `7dcdd70` plus its benchmark
  evidence commit. Its clean contractual report passes the 10,000-sleeper,
  timer, idle, starvation, and V6 controls; only the already-accepted
  100,000-sleeper RSS gate remains red, while that workload's timer controls
  pass. Raw report `/private/tmp/aurora-phase56-after-transfer.json`, SHA-256
  `209baaf5264fe469db9f88c2c7aa235fce2d2505e3d233eb0baad69fbe060bb7`.
  Phase 5.7 pinned-worker multicore is next, and no Phase 5.6 text or test
  claims parallel task execution.
- Phase 5.7 pinned-worker multicore is implemented at `6fb5efb`. The runtime
  now creates one scheduler/reactor per OS worker,
  defaults to `available_parallelism`, accepts a strict positive
  `AURORA_WORKERS` override, assigns prepared tasks round-robin, and never
  moves a coroutine after assignment. Queue and Task handles use synchronized
  cross-worker state; task IDs are coordinator-global; fatal errors, root
  completion, shutdown, inbox draining, cancellation, and generated direct
  cleanup are coordinated without reintroducing a periodic idle poll.
- Task startup now follows prepare, register, publish in both MIR and direct
  paths. TaskGroup membership and every captured Queue producer are visible
  before a prepared task can enter a remote worker inbox, closing the
  immediate-completion/early-Queue-close race. Four-worker behavior tests pin
  Queue/Task parity, no loss or duplication, producer-local FIFO, complete
  atomic output lines, cancellation, distinct simultaneous failures, result
  claim atomicity, worker affinity across yield/timer/Queue waits, and
  shutdown-spawn cleanup.
- The mandatory multicore calibration is green on the Batch 4 host. The final
  clean-tree contractual run's seven alternating paired repetitions measured
  a four-task/one-task median ratio of `1.077123x` against the `1.6x` ceiling,
  with `393.61%` median four-task process CPU and low MAD. The first
  calibration exposed a benchmark-only macOS
  defect: `proc_pid_rusage` CPU values are mach absolute-time ticks, not
  nanoseconds. The runner now applies `mach_timebase_info` (`125/3` on this
  host), and a behavioral host-runner test pins the conversion instead of
  weakening CPU corroboration.
- Phase 5.7 focused evidence is green: 1,072 compiler-library tests
  under default parallelism, 118 native-runtime tests twice under default
  parallelism, 166 runtime-value tests, all four new four-worker CLI tests on
  MIR and direct, AU4006 override diagnostics on both backends, the explicit
  one-worker fairness proofs, 45 benchmark-runner tests, warning-denied
  Clippy, formatting, and diff hygiene. Frozen compiler coverage passes at
  69,108/71,883 lines (96.139560%), 4,581/4,726 functions (96.931866%), and
  101,829/107,849 regions (94.418122%), above the unchanged
  96.13/96.89/94.35 floors. The closure uses only observable fault,
  shutdown, AU4006, and direct Queue-registration tests; no synthetic test or
  exclusion was added.
- Exact full Phase 5.7 `npm run ci` is green: 45 benchmark-runner tests; 288
  CLI and 1,072 compiler-library tests under default-parallel Rust; the full
  forced MIR/direct fixture matrix in 559.03 seconds; 85 LSP tests; 13
  extension tests; compiler and 100% LSP coverage; reference integrity over 34
  pages, 247 fences, and 118 verified blocks; all 683 migration manifests;
  docs; audits; warning-denied Clippy; and hygiene. The allowed
  `rustls-pemfile` unmaintained warning remains.
- Phase 5.7's clean-tree contractual report is complete at `6fb5efb`, with an
  empty dirty-file list and no competing processes. The 10,000-sleeper,
  standalone timer, idle, starvation, V6, and mandatory multicore gates pass.
  The multicore paired median ratio is `1.077123x`, ratio of medians is
  `1.056700x`, and all seven pairs pass with `393.61%` median four-task CPU.
  The 100,000-sleeper plus 1,000-timer workload is the sole red gate under the
  accepted Phase 5.4 RSS escape hatch at 1,989,033,984 bytes worst RSS; its
  5 ms arm span and 3 ms p99 pass. Raw report
  `/private/tmp/aurora-phase57-after-pinned-worker-multicore.json`, SHA-256
  `6d47c90d3dd9eb85421245c92aa3d12b01cb58ddf9ac0819b0e210c14123531d`.
  The benchmark evidence is committed at `f601fc7`.
- Phase 5.8 typed select is active. Provisional ADR-0034 landed alone at
  `ec3fd61` before implementation. It specifies a variadic positional builtin
  over Queue, Task, and relative-Duration sources; the typed
  `SelectOutcome[Q, T]` result; cancellation-first then lowest-index
  arbitration; common-base deadlines; non-repeatable Task observation-right
  consumption and loser abandonment; and check-subscribe-recheck with
  idempotent loser cleanup. No statement syntax is added.
- Phase 5.8 implementation and focused verification are complete. MIR and
  direct execution share one composite scheduler wait with cancellation-first,
  original-index arbitration, post-validation common-base deadlines, atomic
  Queue receive, Task observation claims, direct cross-worker wakeups, and
  rollback-safe loser cleanup. Both adapters validate typed source metadata
  and malformed descriptors with `AU4001`; the direct backend uses the owned
  internal `aurora_direct_select(tuple_ptr)` ABI. Focused gates are green for
  40 compiler select tests, all fixture families, four forced-backend
  four-worker CLI parity tests, 89 LSP tests, 13 extension tests, 119 verified
  reference blocks, docs, formatting, and hygiene. Frozen compiler coverage is
  green at 69,985/72,794 lines (96.141165%), 4,634/4,779 functions
  (96.965892%), and 103,033/109,068 regions (94.466755%), above the unchanged
  96.13/96.89/94.35 floors. The coverage closure contains only observable
  semantics, diagnostics, recovery, parity, and malformed external-ABI tests;
  no synthetic coverage test or exclusion was added. Exact full CI is green:
  45 benchmark-runner tests, 292 CLI tests, 1,105 compiler library tests, the
  forced MIR/direct matrix in 820.09 seconds, 89 LSP tests, 13 extension tests,
  both coverage gates, reference integrity, docs, audits, warning-denied
  Clippy, and hygiene over the Phase 5.8 snapshot. A pre-existing MIR TCP test
  ordered `peer_addr` after `shutdown_write`; contention reproduced the race
  and the test now proves live addresses before shutdown without changing
  runtime code or timeouts. The user-owned `personal/file_ops.au` remains
  byte-identical and excluded.
- Phase 5.8's clean-tree contractual report at `3e15b8a` has empty dirty and
  competing-process inventories. The 10,000-sleeper, timer, idle, starvation,
  and mandatory multicore gates pass. All seven multicore pairs pass with a
  1.020775x paired median ratio, 1.021596x ratio of medians, and 398.54%
  median four-task CPU. Massive concurrency remains the sole red gate under
  the accepted escape hatch at 1,720,057,856 bytes, with its 4 ms arm span and
  2 ms p99 passing. Raw report
  `/private/tmp/aurora-phase58-after-typed-select.json`, SHA-256
  `f72889aa83b8a222517808ef39df91d62a175109bc8806c3628602884a8c9ea2`.
- Phase 5.9's provisional ADR-0035 is committed independently at `cc450c9`.
  It specifies a documented default worker derivation, exact positive
  `AURORA_BLOCKING_WORKERS` overrides, optional positive pending-queue
  capacity through `AURORA_BLOCKING_QUEUE_CAPACITY`, FIFO scheduler-aware
  admission, a precise pre/post-acceptance timeout and cancellation boundary,
  lazy all-or-nothing worker startup, fatal pre-user-code `AU4006`
  configuration diagnostics across MIR/direct/standalone execution, and the
  deterministic resolver-saturation completion matrix. The implementation
  now provides exact configuration decoding, lazy process-lifetime
  all-or-nothing startup, bounded FIFO scheduler-aware admission, atomic
  acceptance handoff, late-result disposal, panic containment, and
  resolver/TCP recovery on the shared pool. The final independent audit found
  no product, concurrency, parity, test-matrix, documentation, or reference
  defect. Exact full CI is green with 296 CLI tests, 1,130 compiler tests, the
  serialized parity matrix in 837.22 seconds, 89 LSP tests, 13 extension
  tests, reference/docs/audits/Clippy/hygiene, and both coverage gates. Frozen
  compiler coverage is 70,514/73,341 lines (96.14540298059748%),
  4,683/4,830 functions (96.95652173913044%), and 103,704/109,782 regions
  (94.4635732633765%). No synthetic coverage test or exclusion was added;
  three unreachable defensive admission branches were restructured away.
  The clean-tree contractual benchmark at `d921313` is fully green on the
  Mac14,9 M2 Pro: 10,000 sleepers peak at 206,962,688 bytes; standalone timer
  p99 is at most 3 ms; idle CPU peaks at 0.001075%; starvation latency peaks
  at 18 ms; all seven multicore pairs pass with a 1.020214x paired median
  ratio and 398.49% median four-task CPU. The 100,000-sleeper plus
  1,000-timer gate also passes for the first time at 1,457,848,320 bytes,
  4 ms arm span, and 3 ms p99. Raw report
  `/private/tmp/aurora-phase59-after-configurable-blocking-pool.json`, SHA-256
  `d9947ddc4c65c7ff7f592585d85530f92f10045b73fa66f25dfd5a1b2dabf21a`.
  Phase 5.9 is complete.
- Phase 5.10's provisional ADR-0036 is committed independently at `ad6bef6`.
  Its implementation adds typed, always-present `call_frames` and
  `task_ancestry` arrays with innermost-first call order, youngest-first task
  order, exact per-frame paths, and once-only capture before cleanup or task
  state reset. MIR and direct execution share the model; native JSON runs use
  an exact trap-intent marker plus a separate bounded structured-record pipe,
  while ordinary nonzero program statuses stay ordinary and no post-launch
  protocol outcome may trigger automatic fallback. Compiler analysis and the
  LSP forward the additive records without changing semantic interface
  version 2. Both diagnostic-note parity normalizers are gone. All 53
  maintained run-fail oracles pin a full call chain: 47 were regenerated and
  the 6 already framed remain exact. Maintained README, tutorial, Manual,
  architecture, changelog, ADR-index, and reference-integrity surfaces are
  updated. Independent audit defects covering post-launch fallback,
  inherited internal descriptors/environment variables, and child human
  output after a signalled record failure are fixed and regression-tested.
  Compact metadata/storage at `1e1263d` and boxed, spawning-side task-state
  construction at `c3278c4` reduce retained metadata and child scope stack
  pressure without changing observable frame semantics. Observable closure
  commit `181204b` pins restoration of outer task ancestry after a nested
  runtime scope. Exact-clean CI, the contractual benchmark, final compiler
  coverage, and the one-time `96.13/96.90/94.46` re-ratchet are complete;
  their exact counts and hashes are recorded in the current-stage summary
  above. The massive RSS result uses the documented 16 KiB-page escape hatch,
  and the 100,000-sleeper claim is withdrawn. Exact-clean settled-tree CI at
  `77c999d` passed the 45 benchmark-harness tests, 300 CLI tests, 1,150
  compiler-library tests, forced MIR/direct parity in 685.76 seconds, 90 LSP
  tests, 13 extension tests, compiler and 100% LSP coverage, reference and
  stale-syntax integrity, docs, audits, warning-denied Clippy, formatting, and
  hygiene.
- Follow-up found during Phase 5.3: pre-existing `try` propagation inside
  mutable Vec iteration can bypass writeback on both backends; explicit
  `return`, `break`, and `continue` are correct. Track separately from the
  safepoint stage.
- Follow-up found during Phase 5.7: the direct backend rejected `int32 !=
  int32` when one operand came from a function result while MIR accepted the
  expression. The four-worker failure fixture uses equivalent positive
  equality so this unrelated inference/lowering discrepancy does not expand
  the scheduler ticket.
- Phase 5.7 worker-thread spawn and per-worker reactor initialization failures
  are now deterministically fault-injected. Recovery terminalizes pending
  handles and runs cleanup exactly once even when cleanup itself panics. A
  persistent kernel-level `mio::Waker` failure still has no portable recovery
  without a second control primitive; the runtime preserves durable control
  state, retries shutdown notification, reports the fatal error, and keeps the
  ratified no-periodic-tick idle contract.
- Standing rules: behavior-focused coverage only; the one-time Batch 4
  re-ratchet is complete at `96.13/96.90/94.46`; contained semantic gap-fills
  may proceed provisionally, but larger language/runtime questions stop for
  review; reference and parity surfaces move with behavior.

## Batch 3 of 6 (complete)

- Authorized target: close B3.0-a through B3.0-e in separate test-first
  commits, then perform the ratified ADR-0022 capability-syntax migration,
  complete the post-migration reference/parity/coverage/full-CI checkpoint, and
  stop without beginning Phase 5.
- Required order: artifact-cache integrity; heterogeneous `enumerate`/`zip`
  direct lowering; tuple equality; `int64` length-surface unification; the
  diagnostic/comment polish packet; ADR-0022 inventory and migration; final
  checkpoint gates and one coverage re-ratchet.
- Entry state: clean at `4929bab`. Old coverage-only build output was cleaned
  under the repository hygiene rule before the repeated Batch 3 gates.
  Prerequisite hygiene repair `18b7f00`, Part-0 ratification commit `19a10f4`,
  completed B3.0-a commit `6afe47c`, and completed B3.0-b commit `fc22696` are
  isolated. B3.0-c is exact-tree green and isolated in `e05c5e6`; B3.0-d and
  B3.0-e are both exact-tree green and committed in isolation. B3.0 is closed,
  and the first ADR-0022 capability-syntax migration landed across §1-§7.
  A line-by-line audit after checkpoint commit `91e0d5f` found binding
  ADR-0022 gaps; the corrective pass closed them and a fresh exact-tree
  `npm run ci` is green. Batch 3 implementation and verification are complete
  at the requested checkpoint; see `work/2026-07-27-batch3-checkpoint.md`.
  Post-gate coverage cleanup leaves `target/` at 6.8 GiB with 193 GiB free.
  The corrective tree is committed at `1c249ab`; nothing is pushed.
- Batch 2 ADR disposition: ADR-0018, ADR-0019, ADR-0020, ADR-0021, ADR-0023,
  ADR-0024, ADR-0025, ADR-0027, and ADR-0028 are Accepted as implemented.
  ADR-0026 and ADR-0030 become Accepted with their required B3.0 amendments;
  ADR-0029 is Accepted with the B3.0-b function-wide per-loop binding-slot
  isolation amendment. ADR-0031 remains Accepted. Acceptance does not by itself
  claim implementation or gate completion.
- ADR-0022 is Accepted with all ten binding answers and the Range ruling.
  ADR-0009 is superseded in part; ADR-0005, ADR-0006, ADR-0013, ADR-0016,
  and ADR-0017 are amended. The first coordinated source flip and cache-v4
  invalidation are committed. The corrective worktree adds independent
  semantic-interface schema version 2, a complete manifest-v2 preservation
  ledger, strict builtin inventory, and the missed binding semantics.
- B3.0-a implementation: cached native entries now atomically publish a
  platform-native `program`, its `program.sha256`, and a key-bound unique
  `entry-id`; every hit uses bounded no-follow reads and verifies identity,
  digest, regular-file/execute state, size, and native launch shape. Aurora
  materializes the verified bytes into a private per-launch executable and
  invokes it with raw `execv`, preventing both cache-path substitution and the
  macOS ENOEXEC shell fallback. Exact-entry quarantine makes corruption and
  executable-format failure rebuild without racing a concurrent replacement;
  environmental launch failures preserve valid cache state. Private cache-root
  trust, exact `0700` creation under a permissive umask, lease-protected stale
  launch cleanup, owner-aware cache-stage cleanup, and runtime-archive memo
  invalidation are pinned. Cold publication is keyed by the exact archive
  bytes and ordered native link arguments used by the link, so an immediate
  warm run no longer needs the old settle-and-delete workaround. The cache
  format tag is bumped to v3, and behavioral regressions cover the verified
  hit, corruption, non-regular members, cleanup, and preservation paths.
- B3.0-a first-pass evidence: all behavioral, parity, LSP, extension, coverage,
  reference, docs, audit, and Clippy gates passed. Final hygiene exposed
  committed trailing whitespace in `personal/file_ops.au`; prerequisite commit
  `18b7f00` repairs that non-semantic baseline so a pre-commit full gate can
  genuinely pass. The cache review then strengthened launch isolation and the
  regression matrix.
- B3.0-a disposition: complete and exact-tree decision-gate green. `npm run ci`
  passed 265 CLI tests, 897 compiler tests, forced MIR/direct parity, all 70
  LSP tests, all 13 extension tests, reference integrity, docs, audits, Clippy,
  hygiene, and both coverage gates. Compiler coverage is `64,410/67,039`
  lines (96.08%), `4,158/4,295` functions (96.81%), and
  `94,473/100,184` regions (94.30%); LSP coverage remains 100%. No synthetic
  coverage test, exclusion, or coverage-only branch was added. The exact
  network cases also passed outside the restrictive sandbox. Post-gate
  `target/` size was 14 GiB with 157 GiB free, so no cleanup threshold was
  crossed.
- B3.0-b disposition: complete. ADR-0029 now records function-wide target-slot
  isolation for every
  `for` branch, so later loops may reuse source names with different types.
  `zip(numbers, words)` followed by `zip(words, numbers)` reusing
  `number, word` is the mandated acceptance case. The run fixture extension is
  the required red repro: MIR succeeds while the pre-fix forced direct path
  traps with `AU4001`. Fresh typed target slots are implemented for lockstep,
  Range, Queue, Vec, Set, and recursive tuple targets, with iterable evaluation
  outside the target scope and the same physical slot threaded through
  mutable-Vec writeback. All 55 focused MIR tests pass, and forced MIR/direct
  runs match the `enumerate_and_zip`, `tuple_for_pattern_queue`, and
  `vec_borrow_mut_iteration` oracles. Compiler coverage is green at
  `64,476/67,106` lines (96.08%), `4,162/4,299` functions (96.81%), and
  `94,558/100,270` regions (94.30%), with no synthetic coverage test or
  exclusion. The exact `npm run ci` decision gate passed 265 CLI tests, 900
  compiler tests, forced backend parity, all 70 LSP tests, all 13 extension
  tests, both coverage gates, reference integrity, docs, audits, Clippy, and
  hygiene.
- B3.0-c disposition: complete. Structural `==` and `!=` are implemented for
  tuples whose elements are equatable, while tuple ordering remains rejected.
  Symmetric recursive tuple-literal context, exact same-static-type checking,
  non-consuming retained operands, first-false comparison-chain behavior,
  chain mutation-conflict diagnostics, and metadata-independent runtime
  equality all pass focused compiler tests.
  Forced MIR and direct runs match the nested `Option`/`float32`, non-copy
  `(String,)`, generic-float32, `==`/`!=`, once-only, and short-circuit fixture
  oracle. ADR-0026 is Accepted; the Manual, tutorial, maintained example,
  analysis/LSP regression, reference gate, and executable reference are
  aligned. Compiler coverage is green at `64,588/67,216` lines (96.09%),
  `4,176/4,313` functions (96.82%), and `94,731/100,444` regions (94.31%),
  above the frozen `96.07/96.81/94.29` floors with no synthetic test or
  exclusion. The exact `npm run ci` decision gate passed 265 CLI tests, 905
  compiler tests, forced backend parity, all 71 LSP tests, all 13 extension
  tests, both coverage gates, reference integrity, docs, audits, Clippy, and
  hygiene. Post-gate `target/` size is 19 GiB with 149 GiB free, below both
  cleanup thresholds.
- B3.0-d disposition: complete. `String.len()`,
  `String.byte_len()`, `Vec.len()`, `Map.len()`, and `Set.len()` must return
  `int64` consistently with builtin `len(...)`, with compatibility narrowing,
  LSP, examples, tutorials, reference, and resource-cap wording updated in the
  same test-first decision commit. Implementation, focused behavior, both
  backends, all 72 LSP tests at 100% coverage, all 13 extension tests,
  reference/docs gates, and compiler coverage are green. Coverage is
  `64,612/67,239` lines (96.09%), `4,179/4,315` functions (96.85%), and
  `94,761/100,470` regions (94.32%), above the frozen floors without synthetic
  tests or exclusions. An earlier gate attempt passed all code, parity, LSP,
  extension, and coverage stages before finding a line-wrap-sensitive reference
  assertion; that guard is repaired to pin the same normative statement without
  depending on its wrapping. The exact full-repository `npm run ci` decision
  gate is now green end to end: formatting, 916 compiler tests, 265 CLI tests,
  every fixture and package suite, the 516.80-second forced MIR/direct parity
  matrix, all 72 LSP tests, all 13 extension tests, compiler coverage, 100% LSP
  coverage, reference integrity, docs build, npm and Rust audits, Clippy with
  warnings denied, and hygiene.
- B3.0-e closed the four polish items in one isolated commit: clone-safety-aware
  `AU3005` guidance, the dedicated `AU2007` builtin-redefinition code,
  access-kind-specific `AU3002` recovery help, and the stale pre-selector
  comment in `backend_parity.rs`. Its full `npm run ci` was green end to end:
  918 compiler unit tests, 265 CLI tests, the forced parity matrix in 529.30s,
  73 language-server tests, 13 extension tests, coverage at 96.12/96.85/94.32
  against the frozen 96.07/96.81/94.29 floors, reference integrity, the docs
  build, both audits, Clippy with warnings denied, and hygiene.
- Batch 3 corrective disposition: complete and exact-tree gate green. The
  Range modifier ruling, capability-position diagnostics, retained
  shared-match places, mutable-source alias rejection, borrowed-return
  containment docs, semantic-interface schema version 2, retired-syntax gate,
  manifest-v2 preservation ledger, strict builtin inventory, and release notes
  are integrated.
- Migration accounting: 1,260 semantic occurrences and 832 findings are
  recorded with zero unresolved. All 773 pre-flip bare matches were reviewed:
  416 of 417 place matches became `match own` and one fixture was deleted;
  among 356 temporary matches, 22 became `match own` and 334 stayed bare.
  All 468 bare copy parameters were reviewed: 466 remain bare shared, 2 were
  deleted, and none required `own`. Of 19 borrowed returns, 11 copy returns
  became ordinary owned returns; 8 non-copy/unresolved redesign findings were
  resolved through 6 maintained-fixture redesigns and 2 obsolete deletions.
  The final manifest spans 683 files and all 59 migrator tests pass.
- Strict inventory status: zero rendered-signature/metadata mismatches, zero
  missing sibling-retention applications, zero missing rendered builtin
  variants, zero missing structured call shapes, and zero unlinked signatures.
  The retired-syntax gate has no active finding outside the four exact
  retirement fixtures.
- Final verification: one fresh `npm run ci` passes after exposing and fixing
  a TaskGroup named-argument forwarding regression. It includes 23 Aura unit
  tests, 268 CLI tests, 928 compiler tests, the 732.74-second forced
  MIR/direct parity matrix, 79/79 LSP tests, 13/13 extension tests, reference,
  docs, audits, warning-denied Clippy, hygiene, compiler coverage, and 100% LSP
  coverage. The 928/268 suite counts are gate-condition observations from the
  debug profile with Rust tests run single-threaded; alternate invocations can
  report 927 compiler and 265 CLI tests. Compiler coverage is 64,645/67,244
  lines (96.134971%),
  4,200/4,335 functions (96.885813%), and 94,962/100,649 regions
  (94.349671%); final floors are `96.13/96.89/94.35`. No synthetic coverage
  test, exclusion, or coverage-only branch was added.
- Remaining mechanical closeout: post-gate disposable-artifact cleanup and
  the corrective commit. The initial `cargo clean` removed 56.0 GiB and raised
  free space to 199 GiB. Phase 5 remains unstarted.

## Batch 2 Checkpoint (complete)

- Result: Batch 2 of 5 is complete at its requested checkpoint. Phase 5 was not
  started. B2.0 is fully closed, Phase 3 was already complete on entry, Phase
  3.5 is complete through conditional expressions, membership and comparison
  chains, `enumerate`/`zip`, and `len`/`str`, and Phase 4 is complete through
  the `aura run` backend selector, the content-addressed artifact cache, and
  function-level `aura test` discovery. V6 is diagnosed and halved.
- The full checkpoint report is `work/2026-07-25-batch2-checkpoint-report.md`.
  It carries the B2.0 disposition with repro results, per-phase evidence, the
  Provisional ADR list, the retired-hint list, the worker example path, the
  backend-default decision and its measurements, the V6 findings, coverage per
  logical decision commit, the re-ratcheted floors, and the recommended
  movements between Batches 3 to 5.
- Coverage floors are re-ratcheted once, by downward truncation from the final
  measurement, to lines/functions/regions `96.07/96.81/94.29`. The
  language-server gate remains enforced at 100%.
- The Batch 3 entry ruling accepts ADR-0018, ADR-0019, ADR-0020, ADR-0021,
  ADR-0023, ADR-0024, ADR-0025, ADR-0027, and ADR-0028 as implemented.
  ADR-0026, ADR-0029, and ADR-0030 advance with their named B3.0 amendments.
- Accepted checkpoint amendment: ADR-0031 ratifies `mir` as the `aura run`
  default for the edit-run path and retains `auto` as the `aura build` default.
  It explicitly amends the original interim-`auto` roadmap clause without
  weakening forced-backend parity. The blocker for a native `run` default is
  binary size, not correctness or compile time; a direct hello-world executable
  is about 57 MB, so a first launch costs about 0.8s even on a cache hit.
- Corrected checkpoint coverage is 64,409/67,039 lines, 4,158/4,295 functions,
  and 94,472/100,184 regions. The enforced floors remain
  `96.07/96.81/94.29`, with LSP coverage at 100%.

## Batch 2 Implementation Record (completed)

- Result: Phase 3 is complete and committed through `9ff7e82`, including Duration, deterministic and secure Randomness, recursive JSON, Bytes/codecs/SHA-256, assertion statements, and the maintained application-level retry worker. The editor completion/package repair remains committed at `f34b4de`, the ownership tutorial correction at `6665090`, and proposed future capability-syntax ADR-0022 at `929c0b8`; ADR-0022 is not implemented or mixed into Batch 2 semantics. Phase 3.5 newline continuation is complete and decision-gate green: the lexer tracks and validates nested `()`, `[]`, and `{}`, suppresses ordinary continuation layout while retaining physical spans, preserves delimited expression-`match` layout islands, and reports source-related pairing diagnostics. Parser coverage pins multiline signatures, calls, type arguments, grouping, indexing, and collection literals without changing the trailing-comma, backslash, or single-line string/f-string boundaries. Compiler analysis, the language server, and VS Code newline indentation preserve editor behavior across continued and incomplete source. The normative reference, now-Accepted ADR-0025, maintained example/tutorial, executable-reference gate, frozen coverage floors, forced-backend parity, and exact full-CI gate are aligned.
- Current verification: focused Bytes tests, all fixture categories, language-server regression, executable reference integrity, docs build, `git diff --check`, and the complete exact-tree `npm run ci` gate pass. The exact Bytes-era `npm run coverage:compiler:check` gate passes all 251 instrumented CLI tests, 781 compiler library tests, and supporting suites at 60,768/63,252 lines (96.072851451337%), 3,968/4,091 functions (96.993400146663%), and 88,637/94,027 regions (94.267603986089%), above the frozen 96.06/96.79/94.15 floors. The Bytes coverage gap was closed with observable behavior/diagnostic/backend tests plus removal of unreachable validated-decoder and duplicate adapter branches; no synthetic test or coverage exclusion was added. For `assert`, all nine fixture categories, the focused 12-test compiler assertion suite, the CLI behavior matrix, the full 60-test language-server suite, the full 10-test extension suite, the 33-page executable reference-integrity gate, the docs build, the maintained example smoke, and the complete exact-tree `npm run ci` decision gate pass. The focused compiler coverage includes a source-starting lazy-message ownership regression, and editor coverage pins invalid `assert` diagnostics at the keyword. The exact `assert` coverage gate passes all 256 instrumented CLI tests, 795 compiler library tests, and supporting suites at 60,904/63,399 lines (96.06460669726651%), 3,976/4,099 functions (96.99926811417419%), and 88,875/94,275 regions (94.27207637231504%). Its five-line-only first-pass shortfall was closed with observable exported-runtime diagnostic and refcount tests; no synthetic test or coverage exclusion was added. The retry-worker CLI regression passes its exact 15-line oracle through both MIR execution and a forced-direct binary; it pins recovery, terminal `429`, final-attempt no-sleep/no-RNG ordering, explicit timeouts, and seven real loopback requests. Its exact coverage gate passes all 257 instrumented CLI tests, 795 compiler library tests, and supporting suites at 60,904/63,399 lines (96.06460669726651%), 3,976/4,099 functions (96.99926811417419%), and 88,875/94,275 regions (94.27207637231504%). No synthetic-coverage test, exclusion, or coverage-only production restructuring was added. Lightweight reference and diff checks plus the complete exact-tree `npm run ci` decision gate pass.
- The exact newline-continuation compiler coverage gate passes at
  61,133/63,639 lines (96.06216313895567%), 3,992/4,116 functions
  (96.98736637512148%), and 89,215/94,642 regions
  (94.26575938800956%). Its initial four-line floor gap was closed with an
  observable typed-completion recovery test for an escaped quote inside a
  continued call. No synthetic-coverage test, exclusion, or coverage-only
  production restructuring was added.
- Completed tuple ticket (`1380b8d`): the parenthesized fixed-arity tuple implementation,
  Provisional ADR-0026, normative Manual, maintained example/tutorial, and
  executable-reference packet are integrated. Compiler, fixture, exact
  MIR/direct behavior, language-server, reference-integrity, docs-build, and
  diff checks pass. Product-aware boolean/enum/nested-tuple pattern
  exhaustiveness and teaching diagnostics for recursive tuple fields are
  included. Mutable tuple writeback, equality/order, tuple iteration/methods,
  empty tuples, multi-element trailing commas, and dynamic indexing remain
  outside this minimal ticket.
- Exact tuple coverage passes at 62,917/65,489 lines
  (96.072622883232299%), 4,097/4,225 functions (96.970414201183431%), and
  92,077/97,666 regions (94.277435340855575%). The closure uses observable
  diagnostic, exhaustiveness, ownership, import/generic, runtime, and native
  dispatch behavior only. No synthetic-coverage test or exclusion was added;
  parser/checker/MIR-validation-proven defensive branches were collapsed with
  their invariant checks retained and justified in the dated work note.
- Its complete `npm run ci` decision gate passed before commit, including
  forced MIR/direct parity, 100% LSP coverage, compiler coverage, reference,
  docs, audits, Clippy, and hygiene.
- Completed conditional-expression ticket: Python-style `a if condition else b`
  is integrated with now-Accepted ADR-0027, exact-bool checking, contextual arm
  unification, lazy one-arm execution, conservative ownership-state merging,
  MIR/direct lowering, compiler analysis/LSP coverage, fixtures, maintained
  example/tutorial, and the normative reference packet.
- A full-suite audit of the corrected pre-expression ownership replay found and
  closed three reachable regressions before admission: enum-variant and
  module-qualified paths such as `io.Error.NotFound` and `json.Value.Null` were
  rejected as field reads; module-rooted namespace paths were resolved as
  call-argument places; and copy-typed `mut ` arguments lost their
  retained access while the new source-ordered rejection displaced the
  parameter-aware same-level overlap diagnostic. The complete compiler,
  fixture, and 259-test CLI product suites are green on the repaired tree.
- Exact conditional coverage passes at 63,752/66,360 lines
  (96.06992163954189%), 4,137/4,268 functions (96.9306466729147%), and
  93,478/99,158 regions (94.27176828899331%). The closure uses observable
  semantic, diagnostic, ownership, editor, runtime, and backend-parity tests;
  no synthetic test or exclusion was added. Two duplicated ownership walks
  introduced by the replay repair were collapsed with their invariants retained
  and stated in the source.
- Completed B2.0-b generalization: the ratified builtin no-shadowing rule now
  covers every builtin target rather than the four named in the original repro.
  `impl Sized for Vec[int32]` with a `len` method and `impl Probe for String`
  with a `contains` method were reproduced as accepted programs whose trait body
  was silently unreachable on both backends; both are now `AU2006` at check
  time. The message generalizes to "builtin method", the direct backend's
  existing `BuiltinMember` precedence guard already covers every receiver base,
  and a noncolliding trait method still dispatches on a builtin target.
  Fixtures, a cross-target compiler regression, the maintained example and
  smoke oracle, the traits tutorial, the normative rule, the `AU2006` category
  text, the conformance map, and the reference guard ride the same commit. Its
  exact coverage gate passes at 63,750/66,358 lines (96.06980318876398%),
  4,137/4,268 functions (96.9306466729147%), and 93,474/99,154 regions
  (94.27153720475219%); no synthetic coverage test or exclusion was added.
- Completed membership/comparison-chain ticket: `in`, `not in`, and Python-style
  chained comparisons are integrated with now-Accepted ADR-0028. Equality,
  ordering, and membership now share one precedence level and chain rather than
  left-folding; membership delegates to `contains` or `contains_key` over
  `Vec`, `Set`, `Map` keys, and `String`; chains evaluate every operand at most
  once and short-circuit at the first false link. Five `AU2005` hints are
  retired to pass-through acceptance through a new `.accept` fixture marker.
  Fixtures, the maintained example and tutorial, the normative Manual and
  Grammar, the conformance map, verified reference blocks, and the
  language-server bridge ride the same commit. Its exact coverage gate passes at
  64,028/66,649 lines (96.06745787633723%), 4,145/4,281 functions
  (96.82317215603831%), and 93,930/99,630 regions (94.27883167720566%); the
  closure is observable behavior only, and two branches the replay walk could
  never take were removed with their invariants stated in the source.
- Decision condition: the complete `npm run ci` gate is the final pre-commit
  proof for each ticket.
- Completed `enumerate`/`zip` ticket: both are compiler-known `for` iterable
  forms with Provisional ADR-0029, restricted to `Vec[T]` and `Set[T]` operands
  over the bare-loop borrow default. `enumerate` yields `(int64, element)` and
  `zip` stops at the shorter operand. Both lower to one lockstep loop over the
  position-indexed member the ordinary collection loop already uses, so the
  direct backend needed no change. Fixtures, the maintained example and
  tutorial, the normative Statements and Grammar rules, the conformance map, a
  verified reference block, and the language-server bridge ride the same commit.
  Its exact coverage gate passes at 64,313/66,939 lines (96.07702535143937%),
  4,154/4,291 functions (96.80727103239339%), and 94,351/100,058 regions
  (94.29630814127806%); no synthetic coverage test or exclusion was added.
- Completed `len`/`str` ticket: both are maintained builtin functions with
  Provisional ADR-0030. `len` delegates to the value's own `len()` member and
  produces `int64`, with its domain defined by that member rather than a list;
  `str` is total over the renderable surface and produces the same `String` as
  `print` and f-string interpolation. Both lower by delegation, so the direct
  backend needed no change. Both names are now reserved, which is recorded as a
  source-compatibility change on the status page. This completes Phase 3.5. Its
  exact coverage gate passes at 64,387/67,014 lines (96.07992359805414%),
  4,154/4,291 functions (96.80727103239339%), and 94,439/100,150 regions
  (94.29755366949576%); no synthetic coverage test or exclusion was added.
- Completed Phase 4 selector ticket: `aura run --backend mir|direct|auto` is
  implemented, with `direct` reporting build and launch failures rather than
  degrading and `auto` degrading visibly. Both MIR legs of `backend_parity.rs`
  now pass `--backend mir` explicitly. The default stays `mir`: `auto` pays a
  full compile and link on every run, measured at 1.385s against 0.012s for
  hello-world, so the artifact cache is the precondition for changing it. The
  default lives in one named constant with that reasoning attached. Its exact
  coverage gate passes at 64,388/67,014 lines (96.08141582355925%), 4,154/4,291
  functions (96.80727103239339%), and 94,440/100,150 regions
  (94.29855217174239%); no synthetic coverage test or exclusion was added.
- Completed native artifact cache ticket: `aura run`'s direct path is
  content-addressed on compiler version, host target, backend, runtime archive
  content, and the complete lowered program, which already covers the entry
  source and every dependency. The runtime identity is a content hash memoized
  against a cheap stamp, because a direct build can restamp an unchanged
  archive. Entries publish atomically under `programs/`, `AURORA_CACHE_DIR`
  overrides the location, and a cache failure degrades to an ordinary build.
  Benchmarks: MIR 0.00s, cold compile+link 1.31s, warm first touch 0.81s, warm
  resident 0.01s, with a 57 MB hello-world binary. The default stays `mir`; the
  remaining blocker for a native default is binary size, not compile time. Its
  exact coverage gate passes at 64,396/67,022 lines (96.08188356062189%),
  4,155/4,292 functions (96.80801491146319%), and 94,455/100,165 regions
  (94.29940598013278%); no synthetic coverage test or exclusion was added.
- Completed function-level `aura test` discovery: a file declaring
  parameterless `def test_*()` functions reports one result per function through
  a new named-entry path in the MIR runtime, so each test uses the same runtime,
  scheduler, and trap handling as an ordinary run. Helpers and parameterized
  functions are not discovered, a failing assertion reports its message and span
  against the file, and a file declaring no test functions keeps the file-level
  model unchanged. Its exact coverage gate passes at 64,413/67,042 lines
  (96.07857760806658%), 4,158/4,295 functions (96.81024447031432%), and
  94,490/100,201 regions (94.30045608327262%); no synthetic coverage test or
  exclusion was added.
- Completed V6: the direct backend's narrow-width range check was a two-sided
  signed comparison costing five instructions plus a branch on the result of
  every `int32` operation, against `int64`'s single overflow-producing
  instruction plus a branch. The check is now one biased unsigned comparison,
  which took the ten-million iteration loop from 0.0697s to 0.0327s with
  `int64` unchanged at 0.0111s, so the ratio moved from 6.05x to 2.95x. The
  residual gap is the separate branch itself; closing it means giving narrow
  widths their own arithmetic width, which is a backend representation change
  rather than a contained fix. Both numbers are recorded in
  `benchmarks/direct_integer_loops/README.md` and the benchmark is runnable as
  `npm run bench:direct-integer-loops`. Its exact coverage gate passes at
  64,409/67,039 lines (96.07691045510822%), 4,158/4,295 functions (96.81024447031432%),
  and 94,472/100,184 regions (94.29849077697038%); no synthetic coverage test or
  exclusion was added.
- Resume point: Batch 2 is complete at its checkpoint and every landed ticket is
  full-gated. The only untracked files are the two user-created files
  `hello.text` and `personal/file_ops.au`, which were never staged.
- Phase 4 note: the prepared Phase 4/V6 scratch history under `/private/tmp` was
  based on a commit predating every ticket landed in this batch. It was treated
  as reference material rather than applied; the selector, cache, function-test
  discovery, and V6 work in this batch were derived against the current tree and
  gated here.
- Freeze rule: every semantic addition or correction must update its ADR/reference, fixtures, examples, and tutorials in the same logical commit; full `npm run ci` must be green before each commit.
- Coverage rule: floors stayed frozen at lines/functions/regions `96.06/96.79/94.15` through the batch, with behavior-focused tests only. The one downward-truncated re-ratchet at sign-off has been applied, raising them to `96.07/96.81/94.29`.

## Batch 1 Reference-Freeze Checkpoint (historical)

- Result: Batch 1 of 5 is complete at the reference-freeze checkpoint: P1-P5, the shared structured diagnostic system, MIR call/task backtraces, the executable normative Manual, four provisional semantic gap-fill ADRs, and the one-time coverage re-ratchet all landed together. No Batch 2 or Phase 3 work started.
- Checkpoint disposition (historical): ADR-0014 through ADR-0017 are Accepted.
  ADR-0014, ADR-0015, and ADR-0017 were accepted at the Batch 2 entry gate;
  ADR-0016's text was accepted there and its status became Accepted when
  B2.0-a closed the recorded implementation defect.
- Final compiler coverage: 53,769/55,971 lines (96.065820%), 3,324/3,434 functions (96.796738%), and 78,212/83,064 regions (94.158721%). Enforced floors are 96.06% / 96.79% / 94.15% by downward truncation; LSP coverage remains 100%.
- Quality result: the exact full `npm run ci` gate passes, including the 242-test CLI product suite, 552-test compiler library suite, forced MIR/direct parity matrix, LSP and extension suites, instrumented tests, 29-page reference integrity, docs build, audit, Clippy, and hygiene. No synthetic-coverage test or coverage exclusion was added.
- Historical next step (completed): the ADR-0014 through ADR-0017 disposition
  gate was completed before Batch 2 implementation continued. V6 remains in
  Batch 2 with Phase 4 native work; native backtraces remain in Batch 3 frame
  work.

## Previous Completed Milestone

- Result: Phase 1.5 D3 -> D2 -> D4 -> D5 -> D6 is complete with one full-gated decision commit each. D6 is `683b0cf`; the one-time sign-off coverage ratchet is included in the sign-off commit.
- Final compiler coverage: 51,977/54,114 lines (96.050930%), 3,217/3,326 functions (96.722790%), and 75,590/80,357 regions (94.067723%). Enforced floors are now 96.05% / 96.72% / 94.06% using the established two-decimal downward-truncation policy.
- Quality result: no synthetic-coverage test or coverage exclusion was added. All behavior, backend parity, LSP, extension, instrumented, reference, docs, audit, Clippy, and hygiene gates pass.
- Next: investigate V6's int32/int64 direct-loop inversion before or with Phase 4; Phase 2 has not started.

## Earlier Work Record (stale record recovered 2026-07-10)

- Target: Continue the v1 release-readiness push by auditing the current repo state, then fixing the next concrete gap in coverage, CI, docs/book, release packaging, or hygiene; current pass has validated CI/release/docs workflows, fixed package-example lockfile drift in tests, passed the exact full repo `npm run ci` gate after the latest runtime/native-runtime/integer coverage batch, raised package-manager/runtime/native-runtime/integer coverage, trimmed unused runtime task-join scaffolding, fixed exact integer-to-float conversion for saturating wide integer casts, raised LSP statements/functions/lines to enforced 100%, raised the LSP branch gate to 97%, then closed the remaining LSP fallback-analysis branch gaps and raised the LSP coverage gate to enforced 100% across statements/branches/functions/lines, removed the stale tracked LSP coverage summary artifact from the maintained surface, raised the compiler coverage gate from `80/82/80` to `81/83/81`, added public compiler-surface coverage for escape diagnostics, call arity diagnostics, builtin member mutability metadata, stdout-sink wrappers, builtin `from` imports, imported-function entrypoint handling, and lexer escape/f-string/float edge paths, fixed imported parameterized `main` handling so imported functions are not treated as entrypoints, fixed a runtime-scheduler lost-wakeup race exposed by the compiler coverage gate, passed the exact full repo `npm run ci` gate after those fixes, revalidated compiler coverage after the duplicate builtin import regression, added focused builtin file/network/process member metadata and binding coverage, raised `call.rs` to 99.48% line coverage, added no-manifest symlink import escape coverage and parser edge coverage, raised `parser.rs` to 97.98% line coverage, raised `runtime_value.rs` source-type/wrapper coverage to 78.25% line coverage, raised `native_runtime.rs` resource metadata, cleanup/diagnostic guard, direct opcode wrapper, direct resource type-match/metadata, and arithmetic diagnostic coverage to 72.65% line coverage, raised `builtin_modules.rs` to 100% function / 99.92% line coverage and `integer.rs` to 96.50% line coverage, passed the exact full repo `npm run ci` gate with compiler coverage at 81.97% regions / 83.74% functions / 82.16% lines and LSP coverage at enforced 100%, raised the compiler line coverage gate to `82/83/81`, resolved the npm audit transitive `brace-expansion` advisory by updating the lockfile to 5.0.6, passed the exact full repo `npm run ci` gate with compiler coverage at 82.06% regions / 83.74% functions / 82.24% lines and LSP coverage at enforced 100%, completed a Clippy hygiene pass so the repo Clippy command is now quiet, passed full `npm run ci` again with compiler coverage at 82.07% regions / 83.77% functions / 82.22% lines and LSP coverage at enforced 100%, strengthened `check:clippy` to fail on all warnings with `-D warnings`, passed full `npm run ci` again under that stricter lint gate with compiler coverage at 82.06% regions / 83.77% functions / 82.22% lines and LSP coverage at enforced 100%, fixed the incorrect integer-to-nonnumeric runtime cast diagnostic, added direct-codegen named builtin argument binding coverage and runtime-value resource source-type/wrapper coverage, passed `npm run coverage:compiler:check` at 82.20% regions / 84.22% functions / 82.41% lines, and is continuing through compiler coverage/readiness gaps.
- Latest verified status: added semantic member-call success coverage for the maintained String, Vec, Map, Set, Queue, Task, and `fs.File` builtin method surfaces, then regenerated `target/compiler-coverage.json`, `target/compiler-coverage.txt`, `target/compiler-coverage.lcov`, and `target/compiler-coverage-missing.txt`. The focused semantic test, full serialized `npm run coverage:compiler:check`, exact coverage floor report, `cargo fmt --all --check`, and `git diff --check` pass; `coverage:compiler:check` is now raised to lines/functions/regions `96.01/96.71/93.94`. Current exact compiler coverage is 93.9438% regions / 96.7186% functions / 96.0184% lines, with 3 remaining llvm-cov mismatched-function warnings.
- Previous coverage checkpoint: extended MIR runtime collection helper coverage, analysis source-range and enum inference coverage, package resolver coverage, MIR receiver-mutation detection, defensive MIR builtin collection/queue return-type fallbacks, MIR pattern/function/specialization fallbacks, imported namespace aggregate-map fallback resolution, nested borrow-mut vector return redirection, runtime-value WebSocket host-header edge coverage, runtime-value task-group wake-flag registration coverage, lightweight scheduler external-event fd polling coverage, Rustls WebSocket raw-fd/nonblocking coverage, lightweight scheduler completion/waiter/unbounded-wait coverage, runtime-value process-pipe stderr read plus closed-pipe edge coverage, runtime-value HTTP bad-request/root-path/split-body stream coverage, MIR mutable member-call receiver/borrowed-param writeback coverage, MIR channel `get_or*` / internal queue-iteration member helper coverage, maintained direct-codegen object emission for supported IO/process/network examples, direct native runtime queue wrapper coverage for closed/nonblocking/timeout channel paths, direct native runtime diagnostic coverage for invalid arg buffers, cleanup registrations, queue receivers/timeouts, wait timeouts, and task-group receiver types, native-codegen cleanup-place type resolution coverage for receivers, params, locals, inferred values, unknown-field diagnostics, native-codegen opaque file/process member success-surface coverage, runtime-value lightweight scheduler missing-result defensive-exit coverage, MIR task `result_or_none` / `result_or` nonblocking shortcut coverage for ready, cancelled, and already-cancelled runtime paths, MIR process builtin spawn-failure, timeout, and cancelled-context coverage, MIR filesystem/network builtin `Result.Err` coverage for write, directory, open, connect, listener, UDP, and Unix-socket errors, MIR process-child timeout, cancellation, `wait_or_none`, `wait_ok`, kill, terminate, close, and unsupported-method coverage, MIR process-supervisor start/default-argument, duplicate-name, event wait, empty `wait_or_none`, stop/close, and cancellation coverage, and MIR process-supervisor explicit optional-argument plus `wait_or_none(Some(event))` coverage; regenerated `target/compiler-coverage.json`, `target/compiler-coverage.txt`, `target/compiler-coverage.lcov`, and `target/compiler-coverage-missing.txt`; `cargo fmt --all` passes; the focused MIR, runtime-value, native-codegen, and native-runtime tests pass; and `npm run coverage:compiler:check` passes under the newly ratcheted lines/functions/regions gate `94.33/92.53/92.70`. Current exact compiler coverage is 92.7024% regions / 92.5392% functions / 94.3326% lines, with 3 remaining llvm-cov mismatched-function warnings.
- Current coverage checkpoint: extended MIR runtime helper/operator coverage, native-runtime cleanup/task-boundary coverage, Unix/TLS test socket-path hygiene, runtime-value lightweight-scheduler edge coverage, package graph/cache edge coverage, integer helper simplification, analysis recovery no-progress coverage, parser closure flattening and public lex-error coverage, native-codegen fallback/binder coverage, semantic checker coverage across command/byte/header/timeouts/range/type-substitution helpers, native-codegen positional wait, HTTP bytes timeout, match/branch, receiver-helper, scalar-coercion, boolean-lowering edges, runtime-value process-pipe/process-child/HTTP parser/WebSocket host plus package cache-root edge coverage, native-codegen required-argument/helper thunk coverage, direct cleanup-pop diagnostics, builtin enum payload/type helper coverage, semantic builtin argument helper coverage, native-codegen lookup/default helper closure cleanup, runtime mutex/opaque-value guard closure cleanup, MIR stdout-lock poison-recovery closure cleanup, MIR duration diagnostic edge coverage, MIR runtime helper closure cleanup, runtime-value condvar poison-recovery coverage, semantic grouped/negated const-bool loop coverage, semantic task-start callable-resolution coverage, semantic member-object type-resolution coverage, semantic module namespace/task-call wrapper coverage, semantic borrowed-return diagnostic coverage, semantic generic-enum/module-qualified member fallback coverage, semantic direct plural specialization coverage, MIR inference fallback coverage, and semantic builtin member-call success-surface coverage. Regenerated `target/compiler-coverage.json`, `target/compiler-coverage.txt`, `target/compiler-coverage.lcov`, and `target/compiler-coverage-missing.txt`; `cargo fmt --all`, the focused semantic/native-codegen/runtime-value/package/parser/MIR-runtime/MIR inference tests, full `npm run coverage:compiler:check`, and exact coverage floor reports pass; the focused coverage-only `native_runtime_ffi` target passes from the prior resource-wrapper batch; the normal non-coverage `native_runtime_ffi` target compiles to zero tests; and the compiler coverage floor is report-verified at lines/functions/regions `96.01/96.71/93.94`. Current exact compiler coverage is 93.9438% regions / 96.7186% functions / 96.0184% lines, with 3 remaining llvm-cov mismatched-function warnings.

## In Progress

- Stabilize the frozen 0.1 technical-preview surface through compatibility fixes, parity regressions, and preview-user feedback rather than adding more language syntax.
- Keep the categorized example library, manual, and `tutorials/` synchronized with the implemented language subset whenever behavior changes.
- Preserve the Batch 2 checkpoint compiler lines/functions/regions floor at `96.07/96.81/94.29` and the LSP at 100%; add behavior-focused regression tests without treating marginal compiler coverage growth as the product roadmap.

## Todo

- V6 is complete: the narrow-width range check was halved and both measurements are retained in `benchmarks/direct_integer_loops/README.md`. The remaining lead is narrow-width arithmetic in its own width, which is a backend representation change.
- In Batch 3 frame work, add native direct-backend Aurora call-chain and task-ancestry backtraces, then remove the temporary parity normalization for the three supplemental MIR backtrace note families; primary trap code/message/span parity remains mandatory meanwhile.
- In the same Batch 3 frame work, replace the current flat prose call-chain/task-ancestry `notes` entries with explicit structured frame lists in the diagnostic schema and its CLI/LSP bridges.
- Publish signed 0.1 preview archives for every supported platform after the release workflow has passed on each target.
- Use the host-array / tensor-lite layer as the next ML systems milestone, starting with a small dtype and shape surface before tensor or accelerator syntax.
- Expand control-plane serialization and networking from the current honest baseline only when real agent-service examples require nested schemas, pooling, redirects, HTTP/2, or server-side TLS.

## Done

- Fixed the reported VS Code completion crash on temporarily incomplete function parameter annotations: proved the installed 0.1.0 VSIX contained a stale language-server bundle, added a real stdio protocol regression for the exact editing state, bumped and rebuilt extension 0.1.1 with the current compiler-backed server, force-installed that package locally, and documented the exact compiler build, VSIX packaging, installation, and reload workflow. The 57-test LSP suite, 100% LSP coverage gate, extension checks, 9-test extension suite, packaged-server regression, and installed-server regression all pass.
- Corrected `process.Completed.stdout()` and `stderr()` invalid-UTF-8 traps to the runtime I/O band `AU4005` on both MIR and direct backends; the parity-focused regression executes both methods through both products and pins the unchanged primary message.
- Added MIR runtime trap backtraces with function names and source spans, exact TaskGroup child entry and spawn-site ancestry, and once-only diagnostic annotation; focused compiler and `aura run` regressions pin both structured notes and human rendering. Native backtraces remain explicitly deferred to the Batch 3 frame work, with the forced parity gate temporarily ignoring only the three supplemental MIR note prefixes while still requiring exact primary trap parity.
- Closed Batch 1 P3's previously untracked Queue/Task trait-dispatch parity gap through the preferred contained path: MIR runtime member dispatch now falls back to the sema-resolved user trait implementation for non-builtin `Queue[T]` and `Task[T]` member names, while generic run-pass fixtures keep both handles in the forced MIR/direct parity matrix; also recorded P4's intentional parameter-versus-loop `own` spelling asymmetry in ADR-0006 and the normative Manual.
- Completed the July 13 ratified trust-recovery Phase 1 tickets 1-8: recorded accepted ADRs for D1-D13; added forced-MIR/forced-direct runtime-fixture parity with fallback disabled; implemented contextual `None` and unit equality; contained non-copy borrowed returns; replaced dotted semantic places with root-plus-projection paths; isolated direct-runtime call depth, diagnostics, cancellation fallback, and cleanup state per task with a 1,000-suspended-task regression; moved DNS/connect setup to the bounded blocking service under one deadline; removed environment spoofing from `sys.args()`; corrected runtime, architecture, tutorial, example, and manual claims; independently reviewed and fixed nested-`None`, operator-trait borrowed-return, projected-borrow sibling, diagnostic-ordering, and direct generated-stack unwind regressions; measured the Phase 1.5 migration surface and confirmed `own` is cleanly reservable; and passed the exact full `npm run ci` gate at 96.02% compiler lines / 96.90% functions / 93.96% regions and 100% LSP coverage.
- Completed the July 12-13 language-reference pass: established the Manual as the normative Aurora 0.1 specification; added the complete grammar, names/scopes, static semantics, execution model, diagnostics, and conformance chapters; expanded the declaration, ownership, package, CLI, runtime, limit, and API contracts enough to derive a future language book; added the reference-integrity CI gate; corrected stale Learn/tutorial/backend/API claims; fixed parser, checker, bounded-read, metrics, and hover-contract defects exposed by the audit with unit, fixture, MIR, and direct-backend regressions; and passed the exact full `npm run ci` gate at 96.05% compiler lines / 96.87% functions / 93.95% regions and 100% LSP coverage.
- Completed the July 10 directions 1-5 pass: froze the 0.1 syntax and compiler coverage floor; established a relocatable technical-preview release, CI, documentation, and hygiene surface; added parity, fuzz, scheduler-model/stress, sanitizer, audit, and benchmark safety gates; replaced per-request LSP compiler processes with a persistent, cancellable, dependency-aware service and a small lexical recovery layer; added the ML/agent control-plane foundations (`sys`, `path`, JSON/TOML string maps, logs/traces/metrics, HTTPS/chunked HTTP, and `new`/`fmt`/`test` workflows); fixed all parity and TLS-close regressions discovered by the new gates; eliminated llvm-cov ABI map collisions without changing shipped symbols; and passed the exact full `npm run ci` gate at 96.05% compiler lines / 96.86% functions / 93.94% regions and 100% LSP coverage.
- Finished the April 24 book correctness pass: validated the external first-time-developer review against the VitePress book; removed invalid call-site `` / `mut ` from examples; collapsed runnable Aurora calls and collection literals to current single-line syntax; replaced fragile short-form `Some` / `None` examples with qualified `Option.Some` / `Option.None`; rewrote top-level `try` snippets into function or match shapes; corrected `Vec.insert` / `Vec.swap` contracts; expanded install, current limits, homepage positioning, detached-task wording, and syntax-highlighting tags; and reverified with representative snippet run/checks, `npm run docs:build`, `npm audit --audit-level=moderate`, and `git diff --check`.
- Finished the April 24 native trap-parity follow-up: validated the native direct-backend divergences where cleanup traps replaced the original body trap diagnostic and recursive `with` frames unwound one extra cleanup compared with `aura run`; added failing-first CLI regressions; fixed the direct runtime to preserve the primary runtime diagnostic while draining cleanup and to skip the saturated recursion-depth cleanup registration; and reverified with focused direct-backend cleanup/recursion tests, `cargo fmt --all --check`, and `git diff --check`.
- Finished the April 24 VitePress book depth pass: rewrote the Aurora book toward deeper, human-written language documentation with a stronger home page, a project-driven Learn track, expanded ownership/data modeling/collections/concurrency/I/O/package case-study lessons, richer process/log/worker-pool case studies, and contract-style Manual pages for types, functions, classes, ownership, collections, concurrency, I/O, filesystem, networking, process, packages, CLI/tooling, and the full API index; scrubbed the rendered docs and related proposal text of "new language" framing; corrected stale CLI/API claims such as `run-mir` and `WebSocketListener.close`; and reverified with `npm run docs:build`, `npm audit --audit-level=moderate`, `git diff --check`, `cargo run -p aura -- help`, and a local preview smoke test at `http://127.0.0.1:5173/`.
- Finished the April 24 VitePress book pass: added a maintained VitePress documentation book under `docs/` with a use-case-driven Learn track, a Python-docs-style Manual/API reference track for the current Aurora surface, local search, navigation/sidebar configuration, docs scripts, root README guidance, and clean package metadata; pinned the docs toolchain to the VitePress 2 alpha line to avoid the stable Vite/esbuild audit advisory; and reverified with `npm run docs:build`, `npm audit --audit-level=moderate`, `git diff --check`, and a local preview smoke test at `http://127.0.0.1:5173/`.
- Finished the April 24 post-Round-8 regression fix pass: fixed `for value in queue:` without an active `with TaskGroup` so standalone `TaskGroup()` producers are registered with queues they receive as arguments and queue iteration waits for those producers instead of exiting immediately; fixed direct-backend `with` cleanup registrations so mutated resources are refreshed before callee-propagated traps unwind; added focused CLI regressions for both bugs; and reverified with formatting, compiler check, compiler fixtures, the full compiler lib suite, focused queue/cleanup CLI tests, and the full serialized aura CLI suite.
- Finished the April 24 Round 8 review fix pass: validated and fixed native direct-backend `with` cleanup for callee-propagated runtime traps and recursion-limit traps, zero-producer `Queue[T]` iteration shutdown, `process.Completed.stdout_bytes()` / `stderr_bytes()` short-form `Some` / `None` match inference, non-empty `{...}` Set literals with compiler and LSP fallback support, and the maintained set examples/tutorial text; added focused CLI/compiler/LSP regressions; and reverified with compiler fixtures, the compiler lib/integration suite, the serialized aura CLI suite, LSP tests/checks, `cargo fmt --all --check`, `git diff --check`, and Clippy correctness.
- Finished the April 23 Round 7 review fix pass: validated and fixed the remaining reported defects around direct-backend `with` cleanup on runtime traps, clean-return queue iteration wakeups, annotated empty Set literals, direct recursion diagnostics, streamed `aura run` stdout before external termination, and raw `process.Completed.stdout_bytes()` / `stderr_bytes()` access; added focused CLI/compiler/LSP regressions; updated maintained process examples/tutorials/README text and LSP fallback metadata; and reverified with compiler fixtures, the compiler lib suite, the serialized aura CLI suite, LSP tests, `cargo check`, `git diff --check`, and Clippy correctness.
- Finished the April 23 audit hardening fix pass: fixed the reported `self` non-copy move hole, runtime-error `with` cleanup skipping, duplicate supervisor child leak, stdin editor-analysis lockfile writes, stale LSP completion test, under-validated `main` return types, MIR typed-empty collection lowering, and hyphenated package-name mismatch; added focused regressions for each defect; hardened bounded runtime reads and package git command execution with timed, drained output collection; refreshed affected examples, tutorials, LSP fallback metadata, VS Code syntax coverage, and package lock state; and reverified with focused compiler/CLI/runtime tests, `cargo test -p aura -- --nocapture`, Node LSP/extension tests and checks, `git diff --check`, and `cargo clippy -p aurora-compiler -p aura -- -D clippy::correctness`.
- Finished the April 22 latest-review follow-up pass 3: added failing-first CLI and runtime regressions for queue iteration hanging when a sibling task panics without closing the queue; taught queue-iteration receives in both MIR and direct runtimes to wake on unobserved sibling task failure through the active `TaskGroup`; added group-failure wake-flag tracking plus a missed-wake fix in the lightweight scheduler wait-registration path; tightened task-group cleanup probing so fresh child spawns settle before blocked cleanup waits are cancelled; aligned MIR/native no-timeout `Queue.get_or*` and `Task.result_or*` helpers with the documented immediate fallback semantics without scheduler-yield side effects; fixed direct-runtime fallback-value handling to clone defaults instead of consuming them; manually revalidated the new sibling-panic repro on both `aura run` and a direct-built binary; reverified the compiler fixture suite with `cargo test -p aurora-compiler --test fixtures -- --nocapture`; and reverified the focused runtime regression with `cargo test -p aurora-compiler queue_iteration_wait_wakes_for_unobserved_task_group_failure -- --nocapture`.
- Finished the April 22 latest-review follow-up pass 2: added failing-first coverage for the remaining match-expression move-tracking false positive, the queue-iteration cancellation hang, and swap out-of-bounds message parity; fixed match-expression value-scrutinee first use without reintroducing move-state leaks; removed the abandoned scope-wide task-group cancellation rewrite; added a targeted queue-iteration receive path that threads the active `TaskGroup` cancellation into `for value in queue:` for both MIR and direct backends; aligned the direct-runtime swap diagnostic with MIR; narrowed the concurrency/resource/current-surface tutorials back to the exact supported cancellation behavior; and reverified the tree with `cargo fmt --all`, the targeted CLI regressions, `cargo test -p aurora-compiler --lib -- --nocapture`, `cargo test -p aurora-compiler --test fixtures -- --nocapture`, and `cargo test -p aura --test cli -- --nocapture`.
- Finished the April 22 latest-review fix pass: validated the new review cluster around native bare-`None` coercions, wait-site inconsistencies, checker false positives, and `fs.write_bytes([], ...)` parity; fixed direct-backend coercion for bare `None` across collection literals/member calls and nested `Option[...]` class fields; aligned MIR/native no-timeout `Queue` and `Task` helper semantics with the documented immediate non-blocking behavior; made cancelled `sleep(...)` wake so tasks can observe `cancelled()`, made `wait_any([])` return `TimedOut` immediately, accepted empty byte vectors in `fs.write_bytes(...)`, removed the move-type collection-literal checker false positive, refreshed the maintained concurrency examples/tutorials, aligned the queue fairness CLI regression with the new `Task.result_or(..., timeout=...)` contract, and reverified the tree with `cargo fmt --all`, `cargo test -p aurora-compiler --lib -- --nocapture`, `cargo test -p aurora-compiler --test fixtures -- --nocapture`, and `cargo test -p aura --test cli -- --nocapture`.
- Finished the April 21-22 live eleven-defect fix pass: closed the still-live `/tmp/aurora_review` issues around unannotated `Queue.get_or_none()` / `Task.result_or_none()` match inference, `aura run` partial-stdout loss on runtime errors, `TaskGroup` scope shutdown semantics, cooperative cancellation in CPU-bound lightweight tasks, surfaced task failures via `TaskResult.Error(...)`, literal-`match` and `with` move-state leaks, the self-receiver bound-call false positive, and `Vec.insert(...)` / `Vec.swap(...)` out-of-bounds silent no-ops; added and updated failing-first compiler/runtime/CLI regressions plus maintained examples/tutorial text for the changed structured-concurrency behavior; repaired the broad compiler test harnesses that were still overflowing default test-thread stacks; and reverified the final tree with `cargo fmt --all`, `cargo test -p aurora-compiler --test fixtures -- --nocapture`, `cargo test -p aurora-compiler --lib -- --nocapture`, and `cargo test -p aura --test cli -- --nocapture`.
- Finished the April 21 twelve-finding fix audit: rechecked the specific review-finding list covering MIR fs read caps, compiler-backed LSP invalidation, UNC file URI parsing, architecture-doc concurrency syntax, stale `match mut` bindings, builtin module enum identity, malformed HTTP listener recovery, Unix/non-Unix TLS listener backlog handling, and the non-Unix TLS wait policy; confirmed the current tree already contains those fixes; and reverified them through targeted Rust and Node regression tests plus direct source inspection, so no additional production-code changes were required for that finding set.
- Finished the April 21 Claude review validation pass: replayed the external harness repros under `/tmp/aurora_review` against the current `target/debug/aura`, confirmed that the headline correctness bugs around unannotated `Option` matches from `Queue.get_or_none`, buffered stdout loss on `aura run` runtime errors, missing `TaskGroup` join-at-scope-exit behavior, non-firing `cancelled()` in CPU-bound loops, unrecoverable task runtime failures, literal-`match` and `with` move-tracking leaks, `run`/direct-backend divergence caused by the ownership hole, the self-receiver bound-call false positive, and silent `Vec.insert`/`Vec.swap` OOB no-ops still reproduce, and recorded that the task-failure claim is slightly overstated because the Aurora program terminates with a surfaced diagnostic rather than a host-process panic. 
- Finished the April 21 follow-up fix pass 3: added failing-first regressions for builtin module enum identity across `aura run` and direct-built binaries plus the non-Unix TLS listener wait policy; preserved qualified builtin enum names through sema canonicalization, MIR constructor lowering, and MIR match-pattern lowering so `io.Error.*` / `process.Error.*` round-trip consistently through construction, printing, equality, and `match`; replaced the non-Unix TLS listener fixed-sleep wait path with a readiness wait backed by `mio` plus a shared timeout-policy helper that blocks until real listener progress when the handshake queue is empty; and reverified the tree with `cargo fmt --all`, `cargo test -p aurora-compiler --lib -- --nocapture`, `cargo test -p aurora-compiler --test fixtures -- --nocapture`, and `cargo test -p aura --test cli -- --nocapture`.
- Finished the April 21 post-follow-up review: re-read the latest checker/runtime diffs after the follow-up fix pass, replayed targeted repros for builtin module enum constructors and their interaction with matching/equality, inspected the non-Unix TLS accept helper added by the shared backlog refactor, and recorded the remaining constructor-identity and non-Unix polling issues.
- Finished the April 21 follow-up fix pass 2: added failing-first regressions for stale `match mut` binding use after `mut ` helper calls and module-qualified builtin `io.Error` constructors; invalidated overlapping `match mut` bindings from actual `mut ` call sites without reintroducing dead-branch writeback fallout; unified builtin module-type canonicalization so `io.Error.NotFound` type-checks as `io.Error`; reworked `TlsListenerValue::accept()` onto the shared pending-handshake queue so the non-Unix branch no longer keeps the old inline one-peer-at-a-time handshake path; and reverified the tree with `cargo fmt --all`, `cargo test -p aurora-compiler --lib -- --nocapture`, `cargo test -p aurora-compiler --test fixtures -- --nocapture`, and `cargo test -p aura --test cli -- --nocapture`.
- Finished the April 21 follow-up review: re-read the current post-fix checker/runtime tree, replayed targeted repros against `match mut` mutation-through-call semantics and module-qualified builtin enum constructors, confirmed broad compiler and CLI suites still pass, and recorded the remaining uncovered issues around stale bindings after `mut ` calls, module-qualified enum type identity, and the still-inline non-Unix TLS accept path.
- Finished the April 21 review-finding fix pass: added failing-first compiler/runtime/CLI regressions for the remaining stale `match mut`, TLS accept backlog, and malformed HTTP listener defects; fixed checker-side stale pattern-binding invalidation without regressing dead branches; reworked the TLS listener accept loop so queued stalled peers no longer linearly delay the next valid client while preserving in-runtime scheduler progress; made malformed HTTP requests return `400 Bad Request` and continue the listener loop; updated the supporting compiler test helpers and fixture expectations; and reverified the final tree with `cargo fmt --all`, `cargo test -p aurora-compiler --lib -- --nocapture`, `cargo test -p aurora-compiler --test fixtures -- --nocapture`, `cargo test -p aura --test cli -- --nocapture`, plus direct targeted example/runtime regressions.
- Finished the April 21 post-fix review of the fifth-pass change set: re-read the landed compiler/runtime diffs, replayed targeted adversarial repros against the current tree, and recorded the remaining semantic and listener-path issues that still survive after the fifth-pass fixes.
- Finished the April 21 fifth-review fix pass: validated the fifth-pass external review, added failing-first regressions, fixed the broad `match mut` dead-branch writeback regression, corrected direct-backend bare `None` enum emission, made TLS and HTTP listeners continue past per-connection handshake/request failures, raised the maintained `read_all` ceiling to `64 MiB`, added `431` handling, enabled `Self` in trait/impl parameter positions, restored user-class precedence over builtin variant names, added `io.Error.Cancelled` plus explicit `io.Error.Closed`/`Cancelled` runtime mapping, hardened websocket transport fallback errors, updated the maintained traits and I/O tutorials plus examples, and reverified the final tree with `cargo fmt --all`, `cargo test -p aurora-compiler --lib -- --nocapture`, `cargo test -p aurora-compiler --test fixtures -- --nocapture`, `cargo test -p aura --test cli -- --nocapture`, and `./target/debug/aura run examples/traits/self_parameters.au`.

- Finished the April 20 fourth-review fix pass: closed the fourth-pass externally reviewed defects across recursive indirect enum construction, nested generic trait-bound direct-backend dispatch, `match mut` writeback and nested-aliasing holes, managed `with` resource field moves, MIR/runtime filesystem read-cap parity, supertrait syntax and inherited bounds, `Option.Some(...)` inference, expression-form `match` positions, unreachable enum-arm detection, nested missing-pattern diagnostics, TLS handshake deadline handling, oversized HTTP request `413` responses, websocket error-kind preservation, compiler-backed LSP cache invalidation, and UNC `file://` URI handling; added failing-first compiler, runtime, CLI, and LSP regressions for those paths; aligned the maintained architecture docs, tutorials, and examples with the fixed surface; and reverified the final tree with `cargo fmt --all`, `cargo test -p aurora-compiler --lib -- --nocapture`, `cargo test -p aurora-compiler --test fixtures -- --nocapture`, `cargo test -p aura --test cli -- --nocapture`, `npm test`, `npm run check`, and direct `aura run` smoke runs for the new examples.

- Finished the April 20 third-review fix pass: closed the externally reviewed third-pass correctness and soundness defects around `match mut` rebinding, nested borrow-vs-move aliasing through sibling expression ordering, live Unix-socket listener hijacking, inferred generic-class field arithmetic in MIR, native trait-specialization order dependence, nested-pattern exhaustiveness over the same outer variant, annotation-directed `Option.None` resolution, direct-backend filesystem read caps, TLS server handshake completion and timeout handling, stricter HTTP header validation, and supervisor restart-loop throttling; added failing-first checker/runtime/CLI regressions for the new ownership, match, process, TLS, HTTP, direct-backend, and inference cases; updated the maintained I/O tutorial for the restart-backoff and TLS handshake behavior; and reverified the final tree with `cargo test -p aurora-compiler`, `cargo test -p aura`, `npm run test:lsp`, `npm run check:extension`, and `cargo clippy -p aurora-compiler -p aura -- -D clippy::correctness`.

- Finished the April 20 second-review fix pass: closed the second-pass externally reviewed correctness and soundness defects around inferred enum `match` fallthrough, nested consume-plus-borrow aliasing, reassignment during borrowed iteration, `net.unix_listen(...)` regular-file clobbering, generic-class field arithmetic in MIR, namespace-qualified enum variants, imported-module syntax diagnostic attribution, `match mut` writeback, duplicate nested match-arm discrimination, direct-backend multi-payload enum support, finite-only float parsing, builtin shadowing rejection, and the lightweight-task stack/runtime regressions that were crashing websocket and Unix/TLS examples; restored the maintained 256-frame recursion contract; updated the affected runtime/sema/analysis/MIR/native tests and maintained diagnostics; and reverified the final tree with `cargo test -p aurora-compiler`, `cargo test -p aura`, `npm run test:lsp`, `npm run check:extension`, and `cargo clippy -p aurora-compiler -p aura -- -D clippy::correctness`.
- Finished the April 20 review-hardening fix pass: closed the externally reviewed ownership, concurrency, parser/runtime, HTTP/process, and I/O/networking defects end to end; added failing-first regressions for consume-plus-borrow call arguments, borrowed-vector iteration mutation, explicit non-copy vector indexing, overlapping trait impl ambiguity, large left-associative expression chains, blocked `TaskGroup` cleanup, sleep cancellation propagation, queue fairness, HTTP header injection, large TCP/HTTP payload handling, `read_all` caps, filesystem directory error precision, websocket runtime stability, recursion-depth diagnostics, and the updated compiler-bridge editor surface; fixed the checker, parser, MIR runtime, direct runtime, native backend, lexer, test harness stack sizing, websocket handshake path, and docs/examples to match the hardened semantics; and reverified the finished tree with `cargo fmt --all`, targeted compiler/CLI regressions, `cargo test -p aurora-compiler`, `cargo test -p aura`, `npm run test:lsp`, `npm run check:extension`, and `cargo clippy -p aurora-compiler -p aura -- -D clippy::correctness`.
- Finished the April 19 process-supervisor pass: added the maintained `process.supervisor()` surface with `process.Supervisor`, `process.RestartPolicy`, `process.SupervisorEvent`, and `process.SupervisorWait`; implemented named supervised child processes with restart policy, restart backoff, max-restart limits, and group-aware shutdown across the shared runtime, MIR runtime, direct runtime, and direct backend; added compiler typing plus direct regressions for supervised restart and stop behavior; updated CLI direct-backend product coverage, fallback LSP metadata/completions/return-type inference, the maintained supervisor example, the I/O and current-surface tutorials, the root and CLI READMEs, and the examples index; and reverified the final tree with `cargo fmt --all`, `cargo test -p aurora-compiler --test process`, `cargo test -p aura direct_backend_build_supports_process_module_surface -- --nocapture`, `npm run test:lsp`, `cargo test -p aurora-compiler`, `cargo test -p aura`, `npm run check:extension`, and `cargo clippy -p aurora-compiler -p aura -- -D clippy::correctness`.
- Finished the April 19 process-groups pass: added maintained `group=true` support to `process.start(...)` and `process.run(...)`; implemented Unix process-group creation plus group-aware `kill()`, `terminate()`, and `close()` semantics in the shared runtime child lifecycle; made grouped child cleanup wait for the full process group to disappear before returning; added a regression that proves grouped `close()` tears down descendant processes rather than only the leader PID; threaded the new argument through MIR execution, direct native execution, direct-codegen lowering, CLI integration coverage, examples, tutorials, root/example READMEs, and fallback LSP metadata/tests; and reverified the final tree with `cargo fmt --all`, `cargo test -p aurora-compiler`, `cargo test -p aura`, `npm run test:lsp`, `npm run check:extension`, and `cargo clippy -p aurora-compiler -p aura -- -D clippy::correctness`.
- Finished the April 19 Pythonic convenience API pass: added `Queue.get_or_none(...)`, `Queue.get_or(...)`, `Task.result_or_none(...)`, `Task.result_or(...)`, `process.Child.wait_or_none(...)`, `process.Child.wait_ok(...)`, and `process.Completed.check()` across the checker, MIR runtime, direct runtime, native backend, compiler analysis/completions, and fallback LSP analysis; added failing-first compiler fixtures and process regressions for the new queue/task/process helpers; rewrote the maintained concurrency and process examples plus the concurrency/I/O tutorials to lead with the new linear helper style while keeping `QueueReceive`, `TaskResult`, and `process.Wait` documented as the lower-level surface; updated the root README and examples index to describe the new default queue/task/process style; and reverified the finished tree with `cargo fmt --all`, `cargo test -p aurora-compiler`, `cargo test -p aura`, `npm run test:lsp`, `npm run check:extension`, and `cargo clippy -p aurora-compiler -p aura -- -D clippy::correctness`.
- Finished the April 19 process-module pass: added the first maintained shell-free `process` builtin module with `process.start(...)`, `process.run(...)`, `process.inherit()`, `process.null()`, `process.pipe()`, `process.Child`, `process.Pipe`, `process.ExitStatus`, `process.Completed`, and `process.Error`; implemented timeout-aware child waiting plus explicit `terminate()` / `kill()` / `close()` behavior across the checker, MIR runtime, direct runtime, native backend, compiler-owned analysis/completions, and LSP fallback analysis; added maintained compiler, CLI, example-smoke, and LSP regression coverage for subprocess execution, stdio piping, and builtin member completions; added the runnable `examples/io/process_run.au` and `examples/io/process_pipes.au` examples; aligned the root README, CLI README, examples index, and tutorials with the new process surface and its current limits; and reverified the final tree with `cargo fmt --all`, `cargo test -p aurora-compiler`, `cargo test -p aura`, `npm run test:lsp`, `npm run check:extension`, and `cargo clippy -p aurora-compiler -p aura -- -D clippy::correctness`.
- Finished the April 19 concurrency Pythonic surface reset: removed the legacy `spawn`, `spawn detached`, `select`, `after(...)`, `queue()`, `queue[T]()`, and `tasks()` surface; kept only the structured concurrency model centered on `Queue[T]()`, `TaskGroup()`, `TaskGroup.start(...)`, `TaskGroup.start_soon(...)`, `Task.result(timeout=...)`, `wait_any(...)`, and `wait_all(...)`; renamed and rewired maintained fixtures/examples around the new queue/task semantics; updated the fallback LSP analysis metadata and payload inference to the maintained `QueueReceive`, `TaskResult`, `WaitAny`, and `WaitAll` enums; aligned tutorials, READMEs, and VS Code syntax/snippets with the new surface; and reverified the final tree with `cargo fmt --all`, `cargo test -p aurora-compiler`, `cargo test -p aura`, `npm run test:lsp`, `npm run check:extension`, and `cargo clippy -p aurora-compiler -p aura -- -D clippy::correctness`.
- Refined the April 19 ML systems roadmap so the near-term plan now centers Aurora on subprocess supervision, structured serialization, observability, and a host-side array or tensor-lite layer for NumPy-style local data processing, while scoping full tensor/device placement and distributed runtime support as explicit later phases in the same roadmap.
- Finished the April 19 ML systems roadmap pass: added `docs/ml_systems_support_plan.md` as a forward-looking plan for making Aurora a strong ML systems language without replacing Python training workflows, covering process supervision, tensor/device handle interop, zero-copy/shared-memory transport, structured serialization, observability, cross-cutting compiler/runtime implications, and staged delivery milestones; linked the roadmap from the root README; verified the new markdown links; and recorded the pass in the dated work log.
- Finished the April 19 async file I/O and bounded-queues pass: added bounded `Queue[T]` capacity support with scheduler-aware blocked send wakeups, cancellation-aware `SendError.Cancelled(value)`, and shared send-readiness handling across the MIR runtime and direct backend; routed maintained file I/O through the lightweight-task scheduler via the blocking-I/O pool so ordinary file reads and writes no longer pin a scheduler task on a blocking host thread; added maintained regressions for bounded-queue blocking and scheduler-friendly FIFO file reads; added the runnable `examples/concurrency/bounded_queue.au` example; aligned fixtures, examples, tutorials, root/CLI READMEs, compiler smoke coverage, and LSP fallback docs with `queue(capacity=...)`, `SendError.Cancelled(...)`, and scheduler-aware file I/O; and reverified the final tree with `cargo fmt --all`, `cargo test -p aurora-compiler`, `cargo test -p aura`, `npm run test:lsp`, `npm run check:extension`, and `cargo clippy -p aurora-compiler -p aura -- -D clippy::correctness`.
- Finished the April 19 lightweight-tasks runtime pass: replaced MIR and direct-runtime task spawning so Aurora tasks now run on the shared coroutine scheduler instead of one OS thread per task; added scheduler task-local cancellation propagation for the direct runtime; changed the direct native main wrapper to execute through `aurora_direct_run_root(...)`; added maintained regressions for thousands-of-tasks thread-count scaling and preserved recursion-limit diagnostics on the coroutine runtime; aligned the maintained concurrency and I/O tutorials plus example index with the scheduler-backed task model; and reverified the final tree with `cargo fmt --all`, `cargo test -p aurora-compiler`, `cargo test -p aura`, `npm run test:lsp`, `npm run check:extension`, and `cargo clippy -p aurora-compiler -p aura -- -D clippy::correctness`.
- Finished the April 19 async scheduler and HTTP runtime pass: replaced the remaining `sleep(...)`, queue-wait, and `select` polling paths with the shared runtime scheduler; routed the maintained HTTP listener/request helpers onto the same nonblocking evented runtime as the rest of networking; fixed select-cancellation semantics in both MIR and direct runtime paths so cancelled waits fall through promptly instead of waiting for timeout arms; added targeted regressions for scheduler wakeups, nonblocking HTTP resource invariants, and select cancellation; aligned the maintained tutorials/README surface with the new scheduler-backed model; and reverified the final tree with `cargo fmt --all`, `cargo test -p aurora-compiler`, `cargo test -p aura`, `npm run test:lsp`, `npm run check:extension`, and `cargo clippy -p aurora-compiler -p aura -- -D clippy::correctness`.
- Finished the April 19 architecture documentation pass: reviewed the full Aurora monorepo and added a new `architecture_docs/` documentation set covering the system architecture, AST/source model, lexer, parser, semantic analysis, MIR, MIR runtime, native backend/runtime, package system, CLI/build tooling, editor tooling, testing strategy, and an end-to-end walkthrough, including Mermaid diagrams plus standalone SVGs for the compiler pipeline, runtime layering, and tooling flow; linked the new docs from the root README; verified the markdown links in the new docs; and recorded the work in the dated work log.
- Finished the April 19 evented networking runtime pass: converted the maintained socket-backed runtime onto nonblocking descriptors plus poll-driven waits, fixed websocket accept/connect handshake resumption on nonblocking sockets, made timeout handling honor the caller’s full budget instead of a single poll slice, tightened TLS socket polling so handshake progress can wait on both read and write readiness, added direct runtime regressions for nonblocking descriptor invariants plus timeout-budget coverage, updated the maintained READMEs/tutorials to describe the new socket model accurately, and reverified the final tree with `cargo fmt --all`, `cargo test -p aurora-compiler`, `cargo test -p aura`, `npm run test:lsp`, and `npm run check:extension`.
- Finished the April 18-19 networking expansion/stabilization pass: expanded the maintained `io`/`fs`/`net` surface from the initial blocking file/TCP subset to the richer blocking runtime that now covers byte-oriented file and socket I/O, timeout-aware TCP/Unix/TLS/HTTP/WebSocket operations, UDP, Unix sockets, and TLS; filled the compiler-backed builtin-module completion gap for the new resource members; made the maintained Unix/TLS example self-contained with embedded certificate material; stabilized network example timeouts plus the WebSocket accept/handshake path under full-suite load; removed the dead networking helper/runtime warning leftovers; and reverified the final tree with `cargo fmt --all`, `cargo test -p aurora-compiler`, `cargo test -p aura`, `npm run test:lsp`, and `npm run check:extension`.
- Finished the April 18 I/O and network surface pass: added maintained builtin `io`, `fs`, and `net` modules; introduced `io.Error`, `fs.File`, `net.TcpListener`, and `net.TcpStream`; wired blocking file and TCP I/O through the checker, MIR runtime, native direct backend, public compiler entrypoints, CLI product tests, and language-server analysis/completion surface; added maintained examples plus the `19-io-and-networking` tutorial chapter; aligned root/CLI/tutorial/example documentation with the implemented builtin I/O model; and reverified the final tree with `cargo fmt --all`, `cargo test -p aurora-compiler`, `cargo test -p aura`, `npm run test:lsp`, and `npm run check:extension`.
- Finished the April 18 concurrency surface removal pass: removed the remaining compatibility-era concurrency spellings from the checker and tooling so `Channel[T]`, `channel()`, `task_group()`, `Task.join()`, `Queue.send()/recv()/clone()`, `Task.clone()`, and `TaskGroup.spawn(...)` are no longer part of the maintained surface at all; converted stale positive fixtures, examples, tutorials, and LSP fallback tests to the queue/task-only model; renamed maintained example and fixture stems from `channel*`/`channels*` to `queue*`/`queues*` everywhere except explicit negative regressions for removed aliases; and reverified the compiler, CLI, LSP, and extension checks on the final queue/task-only tree.
- Finished the April 17 concurrency ergonomics redesign: added the maintained `Queue[T]` / `queue()` / `tasks()` / `Task.result()` / `TaskGroup.start(...)` surface as compatibility-first aliases over the existing concurrency runtime, made queue/task handles cheap copy-like values, added `Queue.get(timeout=...)`, updated MIR/direct backend/tooling support for `put` / `get` / `result` / `start`, refreshed the maintained concurrency examples and tutorials to present queues and structured tasks as the primary model, updated regression fixtures and compiler/LSP coverage for the new surface, and verified the full compiler suite, CLI suite, LSP suite, and extension build checks.
- Finished the April 17 review hardening follow-up pass 4: hardened git checkouts against hostile symlinked contents and interactive credential prompts, tightened cached git revision reads with `O_NOFOLLOW`, replaced the `IntegerValue` inherent `cmp` with canonical `Ord`/`PartialOrd` implementations, capped hostile embedded MIR complexity, diagnosed MIR/deadline `Instant::checked_add` overflow instead of firing immediately, added the empty field-path direct-backend guard, documented task-group/refcount runtime invariants, removed the redundant direct-runtime acquire fence, and verified the final tree with the compiler suite, CLI suite, LSP suite, extension checks, and a clippy correctness pass.
- Finished the April 17 review hardening follow-up pass 3: marked the remaining raw-pointer FFI entrypoints as `unsafe extern "C"` with safety docs, tightened git revision validation to reject overly-short hashes, added embedded-input length caps for `aurora_native_run`, replaced the remaining `is_some_and(...).unwrap()` MIR-lowering sites, revalidated that nested pattern payload arity is already rejected recursively by maintained checker tests, and verified the result with the compiler suite, CLI suite, LSP suite, extension build checks, and a clippy correctness pass.
- Finished the April 17 review hardening follow-up pass 2: extended parser recursion guards to statements, types, patterns, and f-string interpolation parsing; kept the recursion cap at `128` intentionally because higher values hit the host stack before Aurora can diagnose; cleaned up partially-written unique temp files on failure; made runtime task/channel locks poison-tolerant; hardened git revision validation plus temp-path generation and Windows replace semantics for atomic cache/lockfile writes; added opaque refcount overflow/underflow guards; fixed float division-by-zero diagnostics to match modulo; restored thread SIGPIPE masks on broken-pipe paths without regressing clean built-binary exits; removed the remaining production `unwrap` / `expect` sites in `sema.rs` / `integer.rs`; and added regression coverage plus maintained-fixture updates for the confirmed issues.
- Finished the April 17 review hardening follow-up: added parser recursion limits and f-string nesting limits, removed the negative-literal inference panic path, validated git branch/tag selectors, made lockfile and git revision-cache writes atomic, made MIR stdout handling poison-tolerant, diagnosed float modulo by zero, switched exact integer-to-float casts to reject silent precision loss, replaced the direct runtime's Arc-based opaque retain/release with explicit atomic reference counting, tightened several checker internal-error paths, added a defensive positional/named call-binding guard, hardened malformed builtin `MapEntry` field typing, and added regression coverage across compiler, package, MIR runtime, native runtime, CLI, and editor-facing tests.

- Finished the April 16 runtime/package hardening pass: replaced direct-runtime opaque allocations with explicit retain/release support, fixed spawned-argument ownership through native thunks, hardened direct-runtime stdout handling so built binaries exit cleanly on broken pipes without global `SIGPIPE` suppression, removed unsafe borrowed UTF-8 decoding in the direct runtime, tightened MIR runtime panic/error paths, hardened git dependency resolution (`--` separation, source validation, hashed cache keys, revision markers, lockfile/version/package validation, dependency-count caps), fixed canonical import-root checks, and added regression coverage across compiler, CLI, and runtime tests.
- Removed the redundant compiler-side `run_*_via_mir` aliases left behind after interpreter removal, collapsed internal coverage onto the canonical `run_*` entrypoints plus explicit `lower_*_to_mir + run_mir(...)` where MIR-level coverage is still intentional, renamed stale CLI tests that still implied a removed `run-mir` path, and hardened git dependency checkout caching to fall back to a temp cache root when a home-directory cache is unavailable.
- Removed the tree-walk interpreter from the maintained Aurora architecture: extracted shared runtime state into `runtime_value.rs`, switched the public `run` path onto MIR, removed the `run-mir` CLI command, deleted `interpreter.rs` / `interpreter_tests.rs`, added dedicated runtime-value coverage, and aligned READMEs/tutorials/tests/work logs with the reduced two-path model (`run` via MIR, `build` via native codegen).
- Finished the April 16 major language-surface pass across compiler/runtime/tooling/docs: richer enum `match` with expression-form and nested/multi-payload patterns, float literal match cases, default trait methods, ordering traits for `<`/`<=`/`>`/`>=`, explicit borrow labels such as `` for borrowed-return lifetimes, positional class constructors, keyword enum payload arguments, bare built-in enum constructors with expected type, explicit `channel[T]()` construction, expanded `spawn`/`TaskGroup.spawn(...)` targets, and an `auto` build fallback that preserves native build coverage for richer source programs.

- Added `aura deps update` and `aura deps update <package>` so branch/tag/default-main git dependencies can be refreshed without deleting `Aurora.lock`, with direct compiler coverage, CLI product tests, and maintained README/tutorial updates for the new workflow.
- Extended the Aurora package system from local path dependencies to git-backed dependencies, with manifest support for `git`, `rev`, `tag`, and `branch`, default `main` branch fallback, lockfile-pinned git revisions, compiler/CLI/LSP regression coverage, and README/tutorial updates for the maintained package surface.
- Implemented the first Aurora package-system milestone with `Aurora.toml` manifests, manifest-rooted `src/` packages, local path dependencies, workspace roots, manifest-aware CLI/compiler entrypoints, relative `Aurora.lock` generation, maintained package examples, tutorial/README coverage, compiler/CLI regression tests, and an LSP compiler-bridge regression for package-aware analysis/completion.
- Added another direct checker/interpreter sweep covering empty-`select` validation, direct index/member assignment helper branches, runtime `main` parameter rejection, extra inferred builtin member types, invalid runtime `select` arms, additional loop-control branches, float-to-int cast overflow edges, map render/equality edges, and current-module namespace fallback resolution; verified the new focused tests and restarted a fresh full `cargo llvm-cov` summary from the updated source tree.
- Extended compiler-backed `analyze` / `complete` and the LSP from local-module behavior to fully correct cross-file definitions for imported items, including fields, methods, variants, and trait methods that resolve back to their defining source files.
- Narrowed the JS fallback so hover and go-to-definition now stay compiler-owned whenever compiler analysis succeeds, using JS only when the compiler cannot analyze the buffer.
- Extended the maintained trait surface with specialized generic trait bounds and operator traits across the checker, interpreter, MIR/runtime, direct builds, examples, tutorials, CLI coverage, and compiler/LSP regression suites.
- Raised the enforced coverage gates after new compiler and LSP regression/unit coverage: compiler to lines `67%`, functions `74%`, regions `67%`; language server to statements `89%`, branches `78%`, functions `98%`, and lines `89%`.
- Raised the enforced coverage gates again after additional fallback-helper, bridge, lexer, call-surface, and AST coverage work: compiler to lines `68%`, functions `74%`, regions `68%`; language server to statements `91%`, branches `82%`, functions `98%`, and lines `91%`.
- Raised the enforced coverage gates again after the April 14 compiler/runtime/helper sweep: compiler to lines `77%`, functions `78%`, regions `78%`; language server to statements `91%`, branches `83%`, functions `100%`, and lines `91%`.
- Expanded direct compiler coverage across `native_codegen`, `native_runtime`, `mir_runtime`, `analysis`, `sema`, `interpreter`, and runnable maintained examples, moving compiler coverage to roughly `77.47%` lines / `78.15%` functions / `78.99%` regions and keeping the LSP at `91.17%` statements / `83.69%` branches / `100%` functions / `91.17%` lines.
- Added another focused compiler helper sweep over `interpreter`, `mir_runtime`, `sema`, and `native_runtime`, moving compiler coverage to `82.45%` lines / `81.35%` functions / `83.69%` regions while the language server sits at `91.49%` statements / `84.08%` branches / `100%` functions / `91.49%` lines.
- Added another April 14 helper sweep across `analysis`, `native_codegen`, `sema`, and `interpreter`, moving compiler coverage to `83.75%` lines / `82.71%` functions / `84.95%` regions and the language server to `93.34%` statements / `86.41%` branches / `100%` functions / `93.34%` lines.
- Completed a fresh full compiler coverage run and raised the measured compiler baseline for that pass to `84.10%` lines / `82.87%` functions / `85.23%` regions while the language server moved to `94.55%` statements / `87.64%` branches / `100%` functions / `94.55%` lines.
- Added another helper sweep across `diag`, `integer`, `ast`, `call`, `lexer`, `parser`, `sema`, and `native_runtime`, then reran compiler coverage to move the compiler to `84.69%` lines / `83.37%` functions / `85.81%` regions.
- Fixed the latest `mir_runtime` helper-test imports, verified the new targeted `mir_runtime` and `sema` tests, and resumed the compiler coverage push from a green baseline.
- Added another dense validation/helper sweep in `sema`, `mir_runtime`, and `native_codegen`, then reran the full compiler coverage pass to move the compiler to `85.02%` lines / `83.54%` functions / `86.07%` regions.
- Added another helper sweep in `lib`, `lexer`, and `interpreter`, then reran the full compiler coverage pass to move the compiler to `85.11%` lines / `83.58%` functions / `86.15%` regions.
- Added another helper sweep in `interpreter`, `native_runtime`, and `native_codegen`, then reran the full compiler coverage pass to move the compiler to `85.49%` lines / `83.84%` functions / `86.54%` regions while the remaining gap stayed concentrated in `sema`, `interpreter`, `native_codegen`, and `mir_runtime`.
- Added another helper sweep in `sema`, `mir_runtime`, `interpreter`, `native_runtime`, and `native_codegen`, then reran the full compiler coverage pass to move the compiler to `85.63%` lines / `83.85%` functions / `86.65%` regions while the remaining gap stayed concentrated in `sema`, `interpreter`, `native_codegen`, and `mir_runtime`.
- Added another helper sweep in `sema`, `interpreter`, `mir_runtime`, and `native_codegen`, then reran the full compiler suite and coverage pass to move the compiler to `86.30%` lines / `84.20%` functions / `87.15%` regions while the remaining gap stayed concentrated in `sema`, `interpreter`, `native_codegen`, `mir_runtime`, and `native_runtime`.
- Added another helper sweep in `interpreter`, `sema`, `mir_runtime`, and `native_runtime`, then reran the full compiler suite and coverage pass to move the compiler to `86.44%` lines / `84.41%` functions / `87.27%` regions while the remaining gap stayed concentrated in `interpreter`, `sema`, `native_codegen`, `mir_runtime`, and `analysis`.
- Added another helper sweep in `interpreter` and `native_runtime`, then reran the full compiler suite and coverage pass to move the compiler to `86.57%` lines / `84.59%` functions / `87.39%` regions while the remaining gap stayed concentrated in `interpreter`, `sema`, `native_codegen`, `mir_runtime`, and `analysis`.
- Added another helper sweep in `analysis`, `sema`, `interpreter`, `mir_runtime`, and `native_runtime`, verified the new targeted tests plus the full `aurora-compiler` lib suite, and resumed the next full compiler coverage run from that green baseline.
- Completed that full compiler coverage run and moved the compiler to `86.78%` lines / `84.74%` functions / `87.59%` regions while the remaining gap stayed concentrated in `interpreter`, `sema`, `native_codegen`, `mir_runtime`, and `native_runtime`.
- Added another checker/runtime helper sweep in `sema`, `interpreter`, `mir_runtime`, and `native_runtime`, verified the expanded `aurora-compiler` lib suite at 213 passing tests, and reran compiler coverage to move the compiler to `86.93%` lines / `84.81%` functions / `87.71%` regions.
- Added another helper sweep in `sema`, `interpreter`, `mir_runtime`, `native_runtime`, and `native_codegen`, verified the expanded `aurora-compiler` lib suite at 214 passing tests, and reran compiler coverage to move the compiler to `87.07%` lines / `84.82%` functions / `87.79%` regions.
- Added another dense runtime/member and helper sweep in `lib`, `native_codegen`, and `mir_runtime`, including a runtime member matrix across `String` / `Vec` / `Map` / `Set` / `Channel` / `Task` / `TaskGroup`, direct thunk helper coverage, and more MIR operator/task helper coverage; reran the expanded `aurora-compiler` lib suite at 216 passing tests and moved compiler coverage to `87.54%` lines / `84.83%` functions / `88.35%` regions.
- Added another helper sweep across `sema`, `interpreter`, `mir_runtime`, `native_codegen`, and `lib`, covering builtin enum-constructor hints, literal-pattern rendering, trait-bound lookup helpers, more MIR operator/task branches, direct thunk helpers, and a dense runtime member matrix compiled through both execution paths; reran the expanded `aurora-compiler` lib suite at 220 passing tests and moved compiler coverage to `88.06%` lines / `85.22%` functions / `88.98%` regions.
- Added another helper sweep across `interpreter`, `mir_runtime`, and `native_codegen` to cover callable-default evaluation, borrowed writeback and spawnability helpers, and more direct type-parameter / opaque-fallback lowering paths; reran the expanded `aurora-compiler` lib suite at 223 passing tests and moved compiler coverage to `88.16%` lines / `85.29%` functions / `89.04%` regions.
- Added a denser runtime/codegen matrix across `lib.rs` and `native_codegen.rs` to drive borrow-mut writebacks, named `range(...)`, `select` arms, cleanup resources, and spawn/task paths through interpreter, MIR runtime, and direct backend compilation; reran the expanded `aurora-compiler` lib suite at 225 passing tests and moved compiler coverage to `88.19%` lines / `85.30%` functions / `89.05%` regions.
- Added another direct-path helper sweep across `analysis.rs`, `interpreter.rs`, `mir_runtime.rs`, `native_codegen.rs`, and `lib.rs`, then reran the full compiler suite and coverage pass to move the compiler to `88.51%` lines / `85.55%` functions / `89.28%` regions while keeping the lib suite green at 228 passing tests.
- Reworked closure-heavy coverage hot spots in `native_runtime.rs`, `native_codegen.rs`, `interpreter.rs`, and `mir_runtime.rs`, then reran the full compiler suite and coverage pass to move the compiler to `88.51%` lines / `87.70%` functions / `89.34%` regions while keeping the lib suite green at 228 passing tests.
- Added another helper/refactor sweep across `native_codegen.rs`, `native_runtime.rs`, `interpreter.rs`, `mir_runtime.rs`, `sema.rs`, `lexer.rs`, and `call.rs`, then reran the full compiler coverage pass to move the compiler to `88.64%` lines / `88.29%` functions / `89.49%` regions while keeping the lib suite green at 230 passing tests.
- Added another helper/control-flow sweep across `native_codegen.rs`, `interpreter.rs`, and `mir_runtime.rs`, then reran the full compiler coverage pass to move the compiler to `88.62%` lines / `88.57%` functions / `89.52%` regions while keeping the lib suite green at 230 passing tests.
- Added another MIR/checker/direct-backend sweep across `mir.rs`, `sema.rs`, and `native_codegen.rs`, then reran the full compiler coverage pass to move the compiler to `89.08%` lines / `89.21%` functions / `89.90%` regions while keeping the compiler suite green at 237 passing lib tests plus the fixture and module suites.
- Added another interpreter/checker/direct-backend sweep across `interpreter.rs`, `sema.rs`, and `native_codegen.rs`, then reran the full compiler coverage pass to move the compiler to `89.34%` lines / `89.34%` functions / `90.17%` regions while keeping the compiler suite green at 241 passing lib tests plus the fixture and module suites.
- Tightened another `native_codegen.rs` error-mapping batch with a macro-based refactor that preserved function coverage while shaving more uncovered backend lines, then reran the full compiler coverage pass to move the compiler to `89.38%` lines / `89.34%` functions / `90.17%` regions.
- Added another helper sweep in `interpreter.rs`, `sema.rs`, and `native_codegen.rs`, then reran the full compiler coverage pass to move the compiler to `89.45%` lines / `89.35%` functions / `90.20%` regions while the remaining drag stayed concentrated in `interpreter`, `sema`, and `native_codegen`.
- Added another checker/runtime helper sweep in `sema.rs` and `interpreter.rs`, then reran the full compiler coverage pass to move the compiler to `90.26%` lines / `89.45%` functions / `90.79%` regions while the remaining drag stayed concentrated in `interpreter`, `sema`, and `native_codegen`.
- Completed the next full compiler coverage run after that helper sweep, moving the compiler to `90.85%` lines / `89.51%` functions / `91.09%` regions while the remaining drag stayed concentrated in `interpreter`, `native_codegen`, and `sema`.
- Added another interpreter-focused helper sweep over runtime equality/casting, `for`/`select`/`eval_expr` control-flow branches, specialized collection constructors, `try`, logical operators, enum members, and index errors, then reran the full compiler coverage pass to move the compiler to `91.29%` lines / `89.63%` functions / `91.35%` regions while the remaining drag stayed concentrated in `native_codegen`, `interpreter`, and `sema`.
- Added another direct-backend constructor/thunk sweep in `native_codegen.rs`, covering receiver/writeback metadata registration for lowered methods plus float/bool/plain-class thunk parameter lowering and unit-return `main` wrappers, then reran the full compiler coverage pass to move the compiler to `91.33%` lines / `89.65%` functions / `91.40%` regions while the remaining drag stayed concentrated in `native_codegen`, `interpreter`, and `sema`.
- Added another checker/direct-backend sweep in `sema.rs` and `native_codegen.rs`, covering default-argument and recursive-type helper paths, reserved built-in `Result`/`Option` name rejection, scalar `to_string` member typing, scalar direct-type rendering, and opaque thunk error handling, then reran the full compiler coverage pass to move the compiler to `91.46%` lines / `89.84%` functions / `91.50%` regions while the remaining drag stayed concentrated in `native_codegen`, `interpreter`, and `sema`.
- Added another direct-backend/interpreter sweep in `native_codegen.rs` and `interpreter.rs`, removing unreachable collection/task clone-specialization branches from the direct backend, adding direct cleanup/task-group smoke coverage, and covering unsigned cast plus unary operator fallback interpreter paths, then reran the full compiler coverage pass to move the compiler to `91.67%` lines / `89.84%` functions / `91.65%` regions while the remaining drag stayed concentrated in `native_codegen`, `interpreter`, and `sema`.
- Added another checker/interpreter sweep in `sema.rs` and `interpreter.rs`, covering specialized enum member diagnostics, member assignment mismatch diagnostics, qualified module class/enum checker paths, imported module runtime evaluation, constructor error handling, builtin propagation on `try`, and more numeric/string runtime paths, then reran the full compiler coverage pass to move the compiler through `91.98%` lines / `90.17%` functions / `92.08%` regions and then to `92.07%` lines / `90.26%` functions / `92.21%` regions while the remaining drag stayed concentrated in `native_codegen`, `interpreter`, and `sema`.
- Flattened several `native_codegen.rs` direct-backend test scaffolds to remove unexecuted panic closures in the coverage denominator, reran the touched direct-backend tests, and then reran the full compiler coverage pass to move the compiler to `92.12%` lines / `90.59%` functions / `92.25%` regions while `native_codegen.rs` rose to `91.47%` lines / `80.36%` functions / `92.71%` regions.
- Fixed compiler-backed `Vec.insert(...)` analysis/completion metadata so the compiler and LSP bridge now report the correct `-> bool` signature instead of the stale `-> None` detail.
- Added practical parsing/formatting and collection-finisher support across the checker, interpreter, MIR/runtime, direct backend, compiler/LSP tooling, fixtures, examples, and tutorials: `parse_int32`, `parse_int64`, `parse_float64`, scalar and boolean `.to_string()`, `String.join(...)`, `Vec.insert(...)` / `clear()` / `reverse()`, `Map.items()` / `entries()` / `clear()` / `extend(...)`, builtin `MapEntry[K, V]`, and owned `Set[T]` collections with `Set{...}` literals, iteration, and the maintained set method surface.
- Added literal `match` patterns over `bool`, integer, and `String` scrutinees across the parser, checker, interpreter, MIR lowering/runtime, maintained examples, CLI smoke tests, and tutorial track, while keeping wildcard exhaustiveness requirements for open-ended literal domains.
- Added builtin owned `Vec[T]` collections across the checker, interpreter, MIR runtime, direct backend, CLI, compiler-backed tooling, fixtures, maintained examples, and tutorials, including list literals, borrow-safe indexing, indexed assignment, by-value/shared/mutable iteration, `len() -> int32`, equality, and the maintained method surface `len`, `is_empty`, `clone`, `push`, `pop`, `get`, `set`, `remove`, `swap`, `contains`, and `extend`.
- Added builtin `String` utility methods, numeric helper builtins, and owned `Map[K, V]` collections across the checker, interpreter, MIR/runtime, direct backend, compiler-backed tooling, fallback LSP analysis, fixtures, maintained examples, tutorials, and CLI smoke coverage, including map literals, indexed map reads/writes, and the maintained `Map` method surface `len`, `is_empty`, `clone`, `get`, `set`, `remove`, `contains_key`, `keys`, and `values`.
- Expanded the maintained `String` utility surface with `split`, `replace`, `to_lower`, `to_upper`, `strip_prefix`, and `strip_suffix` across the checker, interpreter, MIR runtime, direct backend, compiler/LSP tooling, fixtures, examples, tutorials, and CLI smoke coverage.
- Fixed postfix parsing so indexed expressions can chain members and calls correctly again, and locked in compiler/LSP coverage for indexed expressions inside f-string interpolations such as `f"{counts["key"]}"`.
- Fixed `for value in mut vec:` so it now requires a mutable `Vec[T]` place during checking, instead of silently mutating immutable bindings.
- Fixed interpreter and MIR `Vec[T]` equality for mixed-construction vectors, so empty-annotated-plus-push vectors now compare by element contents just like literal-built vectors.
- Fixed the remaining Vec follow-up gaps by requiring mutable places for `mut ` vector iteration and teaching MIR/direct build inference that `Vec[T]()` constructor locals still carry `Vec[T]` types into later `for` lowering.
- Fixed overlapping borrowed call arguments so free functions and method receivers can no longer alias the same place across `mut ` / `mut ` or `` / `mut ` combinations.
- Fixed direct/default native builds for `float64` returns from enum `match` arms that destructure payloads, keeping build parity with `run` and `run-mir`.
- Removed the duplicate prefix spelling for ordinary borrowed parameters so free-function borrows are now written only as `name: Type` / `name: mut Type`, with parser regression coverage and aligned examples/tutorials.
- Fixed direct `check` / `analyze` package-root inference for nested package modules, so opening files like `examples/modules/pkg/user.au` no longer resolves imports through a duplicated path segment.
- Added normal `aura help` / `aura --help` / `aura version` / `aura --version` success paths and documented them in the maintained CLI/tutorial surface.
- Replaced machine-local absolute repo paths in the maintained READMEs/tutorials with portable relative links or `$(pwd)`-style command examples, and refreshed `examples/README.md` to include `examples/modules/trait_impl_imports.au`.
- Documented the current first-user limitations that are still real surface constraints, including no `String(...)` constructor, no bare `Ok(...)` / `Err(...)` constructors, required `Channel[T]` context for `channel()`, and named-function-only `spawn` targets.
- Fixed bare `None` parity across `run`, `run-mir`, and native builds, recovered compiler-backed analysis/completions for buffers with multiple dangling member accesses, and restored source-aware arithmetic runtime diagnostics for built binaries.
- Fixed f-string lexing/parsing so interpolations can contain inner string literals and nested braces, with maintained compiler fixture coverage for both checking and execution.
- Added maintained regression coverage for `Option.None` inference, namespace-qualified imports inside imported module bodies, and closed-channel `select` timers.
- Fixed field-level move tracking for owned member reads so Aurora now rejects reusing a moved field while still allowing access to untouched fields and explicit field reinitialization.
- Fixed `select` with `after(...)` over closed-and-empty channels so timer arms no longer starve behind immediate `recv()` closure results, and added maintained runtime regression coverage for that path.
- Fixed specialized generic trait impl dispatch across interpreter, MIR runtime, and direct native builds, and added maintained examples plus CLI coverage for specialized dispatch and trait-associated methods.
- Fixed direct-backend multi-implementor trait dispatch so bounded generic calls like `animal.describe()` now build natively across multiple concrete receiver types, with maintained example and CLI coverage.
- Reserved built-in type names such as `Task`, `Channel`, and `Result` for the language/runtime surface so user-defined classes, enums, and traits now fail early with a clear diagnostic instead of later type-arity confusion.
- Fixed module-crossing trait impl resolution across checking, interpreter/MIR execution, direct builds, compiler-backed completions, and the LSP bridge.
- Added generic trait declarations plus generic impl headers across the parser, checker, interpreter, MIR/runtime, direct builds, fixtures, examples, tutorials, and CLI smoke coverage.
- Fixed module-qualified `spawn` targets so `check`, `run`, `run-mir`, and `build` now report a user diagnostic instead of letting MIR lowering panic.
- Fixed compiler-backed definitions for namespace-imported symbols and enum variants used in `match` patterns, with matching LSP bridge coverage.
- Added module-qualified type annotations to the maintained module surface and updated the examples/tutorials to use them directly.
- Extended compiler-backed dangling-member recovery so `aura analyze` / `aura complete` still recover symbols and completions when `counter.` is the final buffer line.
- Fixed direct-backend native builds for recursive match payloads and `Task.join()` values that carry plain classes, including spawned functions that return plain-class values.
- Hardened compiler, MIR/runtime, and direct-backend parity around external regression cases, including stdin-backed local-module execution, generic dispatch/composition, borrowed field projections, large negative literals, float rendering, and maintained-example native builds.
- Added a Rust workspace root with `aurora-compiler` and `aura`.
- Added the first compiler modules: diagnostics, AST, lexer, parser, semantic checker, and evaluator.
- Added the first milestone sample program at `examples/point.au`.
- Added `examples/README.md` with instructions for running, checking, and inspecting example programs.
- Added `crates/aura/README.md` with release-build and direct binary usage instructions.
- Added in-repo work tracking under `work/`.
- Verified `cargo test` passes.
- Verified `cargo run -p aura -- run examples/point.au` prints `5.0`.
- Added support for `def name(...):` as shorthand for `-> None`.
- Added support for running top-level script statements without an explicit `main`.
- Renamed primitive language types to explicit spellings like `int32`, `uint64`, and `float64`.
- Renamed the line-printing builtin from `println` to `print`.
- Verified `examples/basic_addition.au` and `examples/top_level_addition.au` both run and print `16`.
- Added `tools/vscode-aurora` as an in-repo VS Code extension package.
- Added `tools/aurora-language-server` as an in-repo LSP package.
- Added a root npm workspace manifest for repo-managed tools.
- Verified the VS Code extension analysis/tests with `npm run check:extension` and `npm run test:extension`.
- Switched the VS Code package from local editor analysis to an LSP client.
- Added a bundled `dist/` build for the VS Code extension so VSIX packaging stays self-contained inside the monorepo.
- Verified `npm run package:extension` produces `tools/vscode-aurora/aurora-language.vsix`.
- Regenerated `docs/aurora_language_proposal.html` from the updated proposal Markdown.
- Added parser, semantic checker, and interpreter support for `if`, `elif`, `else`, `while`, `break`, `continue`, strings, booleans, comparison operators, and compound assignment.
- Added `examples/control_flow.au` and verified the control-flow bootstrap path.
- Improved CLI diagnostics so parser/type/runtime errors render with source context and a caret.
- Staged compiler MIR lowering with explicit basic blocks and a new `aura mir <file.au>` command.
- Added LSP hover, go-to-definition, and document diagnostics on top of the current Aurora-aware analysis layer.
- Added categorized examples covering most of the currently implemented language surface.
- Added a `tutorials/` directory with Markdown chapters for the implemented subset and documented the maintenance rule that examples and tutorials must evolve with the language.
- Fixed LSP false positives for top-level script bindings and added member resolution for parenthesized receiver expressions such as `(dx * dx + dy * dy).sqrt()`.
- Added a repo-level `AGENTS.md` and `docs/testing_strategy.md` to define the test-first workflow.
- Added fixture-based compiler tests for parse/check/run/diagnostic behavior under `crates/aurora-compiler/tests/fixtures/`.
- Added `crates/aurora-compiler/README.md` documenting compiler test layers and fixture categories.
- Added `npm run coverage:lsp` as the repeatable language-server coverage command and documented it in the repo.
- Added `npm run coverage:compiler` and measured the first Rust compiler-library coverage baseline with `cargo-llvm-cov`.
- Added parser, checker, interpreter, MIR, examples, and LSP support for non-generic enums with unit and single-payload variants plus exhaustive statement-form `match`.
- Added parser, checker, interpreter, MIR, examples, tutorials, and LSP support for `for` loops over `range(...)`.
- Added parser, checker, interpreter, examples, tutorials, and LSP support for user-defined instance methods with `self` plus associated methods.
- Added built-in generic `Result[T, E]` and `Option[T]` support across the checker, interpreter, examples, tutorials, and LSP analysis.
- Added fuller mutating receiver semantics with member-target assignment, `mut self`, mutating methods, and regression fixtures.
- Added `try expr` over built-in `Result[T, E]` with checker/runtime support, examples, tutorials, and diagnostics.
- Added `with` scoped cleanup using `close(mut self)` resources, plus examples, tutorials, and runtime cleanup on early return.
- Added bootstrap concurrency with `Channel[T]`, `channel()`, `spawn`, `Task[T]`, `send`, `recv`, `close`, and `join()`, plus examples, fixtures, and LSP support.
- Added bootstrap structured concurrency with `task_group()`, `with task_group() as group:`, `group.spawn(...)`, `group.cancel()`, cooperative `cancelled()`, `select`, and duration literals for `after(...)`, plus examples, fixtures, tutorials, MIR support, and LSP coverage.
- Added explicit detached tasks with `spawn detached`, proposal-level `Channel.send() -> Result[None, SendError[T]]`, and broader `select` send/recv/timer arm support across the compiler, runtime, examples, fixtures, tutorials, syntax highlighting, and LSP.
- Fixed LSP false diagnostics for `after(...)` select timers and duration literals like `5ms` in concurrency examples.
- Added machine-readable compiler analysis output plus `aura analyze` and `aura ast-json`.
- Switched the language server to prefer compiler-owned diagnostics, symbols, hover, and go-to-definition via `aura analyze`, with local JS analysis kept as fallback and for completions.
- Added machine-readable compiler completions via `aura complete`.
- Switched the language server to prefer compiler-owned completions, leaving the JS analysis layer as fallback for incomplete or currently-invalid buffers.
- Expanded the tutorial track so it covers the full currently implemented bootstrap language surface, not just the features already represented by the example walkthroughs.
- Fixed VS Code indentation so pressing Enter after Aurora block headers keeps the expected block indent instead of jumping back to column 0.
- Added an Aurora-specific VS Code Enter handler so indentation now deterministically follows Aurora block structure instead of relying only on editor heuristics.
- Added named arguments for ordinary functions, instance methods, associated methods, and spawned function targets, aligning callable syntax more closely with class construction.
- Added a shared compiler-side call binding layer for user-defined callables and builtins.
- Added named arguments for supported builtins, including `print(value=...)`, `range(stop=...)`, `range(start=..., stop=...)`, `after(duration=...)`, and `Channel.send(value=...)`.
- Added compiler and LSP regression coverage plus categorized examples and tutorial updates for builtin named arguments.
- Added integer-literal range enforcement for fixed-width integer annotations and default `int32` literals.
- Added support for `String.clone()` in the checker/runtime and removed unsupported `String.as_str()` from the documented current surface and completions.
- Improved the diagnostic for builtin method references like `ch.send` so they report a missing call instead of a misleading generic-type error.
- Clarified current limitations and `aura complete` semantics in the README and tutorial track so the documented bootstrap surface matches the implementation more closely.
- Made `aura complete --trigger .` tolerate the common incomplete-editor state where the current buffer contains a dangling member access like `counter.`.
- Made `aura analyze` recover symbols and occurrences for the common dangling-dot editor state while still surfacing the parse diagnostic.
- Added CLI product tests for broken-pipe stdout handling in `ast` and `mir`, and fixed those commands to exit cleanly when piped into consumers like `head`.
- Added `aura build -o <output>` as a bootstrap standalone-binary path by generating and compiling a Rust launcher linked against `aurora-compiler`.
- Added a MIR runtime for the current simpler subset plus `aura run-mir` for exercising that execution path directly.
- Expanded `aura run-mir` so it now covers the current implemented Aurora surface natively through MIR, including concurrency, `try`, and `with`.
- Switched `aura build` from embedding source execution to embedding checked MIR and running it directly through `run_mir(...)`.
- Added backend regression coverage for native MIR execution through both `run-mir` and built binaries.
- Added native MIR support for `try expr`, removing `try` from the backend fallback surface.
- Added native MIR support for `with` cleanup, removing `with` from the backend fallback surface.
- Added boolean operators `and`, `or`, and `not` across the parser, checker, interpreter, MIR lowering, and MIR runtime.
- Added unary minus support across the parser, checker, interpreter, MIR lowering, and MIR runtime.
- Added checker-level use-after-move diagnostics for straight-line moves through function arguments, value receivers, constructors, enum payloads, and channel sends.
- Added clean Aurora diagnostics for division by zero and integer overflow in both the interpreter and MIR runtime.
- Added runtime enforcement for annotated fixed-width integer bindings and assignments instead of silently widening values.
- Unified `main` parameter validation so both execution paths reject parameterized `main` functions during checking.
- Added contextual `float32` literal support so floating-point literals can be used in typed `float32` bindings, parameters, returns, and class fields.
- Added explicit numeric casts with `expr as Type` across the parser, checker, interpreter, MIR runtime, compiler analysis, fixtures, and maintained examples.
- Added user-defined generic `class`, `enum`, and `def` declarations with generic inference across the checker, runtimes, fixtures, examples, tutorials, and LSP fallback analysis.
- Added first-pass traits with `trait`, `impl Trait for Type`, bounded generic functions, trait method checking, interpreter/MIR trait dispatch, compiler-backed trait symbols/completions, and maintained examples/tutorial coverage.
- Added default parameter values on ordinary functions and class methods, including checker/runtime/MIR support, call-site omission handling, and proposal-aligned restrictions on ordering and parameter references.
- Promoted multiple trait bounds with `T: A + B` from an untracked capability to a maintained surface with fixtures, examples, and tutorial coverage.
- Fixed the compiler-backed LSP bridge to prefer the current source-tree compiler via `cargo run` inside the Aurora repo, avoiding stale `target/debug/aura` behavior during local development and tests.
- Added `pass` as a maintained no-op statement for intentionally empty blocks.
- Added the `sleep(duration)` builtin across checking, runtime, MIR, examples, tutorials, and editor tooling.
- Added local file module support with `import`, `from ... import ...`, and `public` module boundaries across checking, interpreter execution, MIR execution, CLI run/build, examples, tutorials, and compiler tests.
- Extended compiler-backed `aura analyze` / `aura complete` and the LSP bridge so stdin/file analysis now resolves local module imports for diagnostics, hover, and completions.
- Added CI-style repo gates plus enforced baseline coverage thresholds for the compiler and language server.
- Fixed generic method inference for method calls on generic class instances inside generic functions.
- Fixed user-defined generic enum unit variants so they retain instantiated type arguments.
- Fixed specialized generic trait impl dispatch for concrete generic instances such as `impl Trait for Box[String]`.
- Raised integer and duration literal parsing to `i128`, including minute duration literals with `m`.
- Added wildcard `case _:` support in statement-form `match`.
- Added trait bounds on generic class and enum type parameters.
- Added empty marker traits with `pass`.
- Rejected direct recursive class fields without `indirect` and added proposal-aligned `indirect` recursive fields to the maintained compiler surface.
- Fixed direct-expression narrow integer overflow checking so runtime arithmetic respects annotated widths even when values flow straight into calls.
- Fixed whole-number float rendering so values like `5.0` and `9.0` preserve their `.0` suffix in output.
- Added ordinary free-function `` and `mut ` parameters across the parser, checker, interpreter, MIR runtime, fixtures, examples, tutorials, and LSP fallback analysis.
- Fixed namespace-imported classes and enums so `import a.b` now supports `a.b.Type(...)`, `a.b.Enum.Variant`, and qualified `match` arms in both the interpreter and MIR execution paths.
- Finished the remaining numeric-runtime gap for true full-range `uint128` execution across the checker, interpreter, MIR runtime, direct backend, fixtures, CLI coverage, and maintained examples/tutorials.
- Clarified in the maintained tutorials/examples that `range(...)` is still limited to the current signed index space in the bootstrap compiler, without freezing that limitation into the proposal.
- Brought several proposal-defined syntax/features into the maintained compiler surface: `copy class`, `indirect Node?`, `str` parameters, `match `, unqualified match variants, `for` iteration over `Channel[T]`, contextual `copy` keyword handling, f-strings, and explicit generic constructor specialization like `Box[int32](...)`.
- Added maintained examples, fixture coverage, tutorial updates, and LSP fallback coverage for those proposal-alignment features.
- Replaced `aura build`'s generated Rust launcher with a native MIR artifact build path that embeds serialized MIR in a native launcher and links it against a compiled Aurora runtime library.
- Added product coverage for stdin-backed native builds with local modules and for binaries that still run after the original source file is removed.
- Added a true direct native backend for a supported scalar/control-flow MIR subset and exposed it through `aura build --backend direct`.
- Switched `aura build` to a three-way backend matrix with `--backend auto|direct|mir-runtime`, where `auto` now tries direct native codegen first and falls back when needed.
- Added compiler-side direct-backend coverage so the enforced Rust coverage gate remains green after introducing native codegen modules.
- Expanded the direct native backend to support floats, plain classes, field access, associated methods, and immutable instance methods, including clean broken-pipe handling for direct-built binaries.
- Expanded the direct native backend to cover the full currently implemented Aurora language surface, including mutable borrows, `range`/`for`, traits, generics, resource cleanup, and concurrency/task-group/select examples.
- Verified direct backend parity against every runnable maintained example by building with `--backend direct` and comparing output to `aura run`.
- Removed `--backend mir-runtime` from the CLI and docs now that the maintained Aurora surface has full native direct coverage.
- Fixed direct-backend parity bugs for float comparisons, float modulo, normal-scope `with` cleanup, scalar return values through `with`, boolean printing, narrow integer overflow checks, and trait method dispatch on builtin types.
- Fixed interpreter `float32` display so round-tripped `float32` values render without leaking binary noise like `3.140000104904175`.
- Fixed generic trait dispatch contamination in the tree-walk interpreter so repeated trait-bounded generic calls no longer reuse the first concrete type across later calls.
- Fixed `mir --stdin` so it now resolves local module imports using the provided path, matching `run-mir --stdin`.
- Fixed explicit built-in enum constructor specialization such as `Result[int32, String].Ok(...)` across checking, interpreter execution, MIR lowering/runtime, examples, and tutorials.
- Fixed imported functions that return module-local classes so the caller can use the returned value's fields and methods without importing the class separately.
- Fixed f-string interpolation diagnostics so inner expression errors point at the interpolation site instead of the start of the enclosing function.
- Rejected mutual recursive class fields without `indirect` and replaced raw recursion stack overflows with a friendly runtime call-depth diagnostic.

## Blocked

- None currently.

## Named IANA Time Zones (complete)

- Target: Work Item 3 (`time-zones` on branch `gemini/time-zones`) adding named IANA time zones (`tz` module) with explicit DST disambiguation, cross-platform database support, and zero binary size overhead for unimported programs.
- Done: Added design checkpoint 57, ADR-0192, `jiff` 1.1 runtime backend (`tz_host.rs` + `tz_host_tests.rs`), `std/tz.au`, `builtin_modules.rs` / `builtin_sources.rs` wiring, compiler unit tests, check/run fixtures, `examples/time/time_zones.au`, MIR + direct CLI tests (`stdlib_time_zones.rs`), LSP completion tests, and manual documentation (`docs/manual/tz.md`). [Work note](2026-12-02-time-zones.md)
- Verified: Runtime `tz` (9/9) and `host_builtin` (32/32), compiler `tz_` and fixture suites, `stdlib_time_zones` (MIR + direct), `check:format`, `check:clippy`, `check:audit`, `check:hygiene`, `check:doc-examples` (1,231/1,231), LSP (190/190), `check-aura-libraries.py`, `check:native-binaries`, zero `jiff`/`tz_host` symbols in `hello_world` and `timestamps.au`, `tz_host.rs` coverage 98.71% lines / 100.00% funcs / 96.33% regions.

## Extended file operations (complete)

- Target: Work Item 4 (`file-ops`) adding richer `fs` metadata, cross-platform permissions, symlink-safe recursive directory operations, one-shot `fs.truncate`, memory-mapped file handles (`fs.Mmap` and `fs.MmapMut`), and task-cooperative filesystem watching (`fs.Watcher`) on branch `gemini/file-ops`.
- Done: Added Checkpoint 58, ADR 0193, `crates/aura-runtime/src/fs_host.rs` and `fs_host_tests.rs`, `crates/aura-compiler/std/fs.au`, `examples/io/file_operations.au`, compiler fixtures, `crates/aura/tests/stdlib_file_ops.rs`, LSP completion test, and manual updates (`docs/manual/filesystem.md`, `api-index.md`, `current-limits.md`, `CHANGELOG.md`). [Work note](2026-12-02-file-ops.md)
- Verification: `fs_host` 11/11 (97.51% line coverage), `host_builtin` 32/32, `builtin_modules`/`builtin_sources` 54/54, fixtures, `stdlib_file_ops` (MIR + direct native), `check:native-binaries` (`hello_world` +1.9%, `tls` +0.8% with `class_drop`/`memmap2`/`notify` absent), `check:clippy`, `check:format`, `check:audit`, `check:hygiene`, `check:doc-examples`, `docs:build`, and LSP 190/190 tests passed.
- Follow-up: Four deferred items touching shared compiler/runtime-value internals (`fs.File.seek`/`tell`/`truncate`, `fs.read_dir` entry error propagation, zero-copy `Span[uint8]` over `Mmap`, and automatic drop cleanup on unclosed `Mmap`/`MmapMut`/`Watcher`) plus refreshing `docs/public/llms-full.txt` on the integration branch.

## Image formats: GIF, WebP, and BMP (complete)

- Target: add GIF reading with animated GIF frames, static lossy VP8 and
  lossless VP8L WebP reading, and uncompressed BMP reading and writing to the
  built-in `image` module with pure Rust decoders and bounded pixel and frame
  caps. Details are in `work/2026-12-02-image-formats.md`.
- Done: added `architecture_docs/59-image-formats-design-checkpoint.md` and
  `architecture_docs/decisions/0194-image-gif-webp-bmp.md`; added pure Rust
  `gif` and `image-webp` dependencies and `crates/aura-runtime/src/bmp_codec.rs`;
  extended `image.Format`, `image.Frame`, `decode_gif_frames`,
  `decode_gif_frames_up_to`, `read_gif_frames`, `encode_bmp`, `info`, `decode`,
  `decode_up_to`, `read`, `encode`, `write`, `write_as`, and `format_of`;
  added runtime, compiler, fixture, CLI, and LSP tests, `examples/io/image_formats.au`,
  and manual updates.
- Verified: `aura-runtime` image and host_builtin tests, `aura-compiler`
  `builtin_modules` and fixture tests, `stdlib_image_formats` on MIR and direct
  backends, LSP tests, `check:format`, `check:clippy`, `check:audit`,
  `check:hygiene`, `check:doc-examples`, `test:docs-site`, `docs:build`,
  `check:native-binaries`, and release binary library and dead-strip checks all
  pass. Coverage is 99.01% lines on `bmp_codec.rs`, 98.34% lines on
  `image_codec.rs`, 100% of new and modified lines on `image_host.rs`, and
  99.89% lines on `builtin_modules.rs`.
- Remaining: none for this scope. GIF and WebP encoding, animated WebP, and
  16-bit, RLE, and OS/2 BMP variants remain unsupported by design.

## Builtin `sqlite` Module (Completed)

- Target and scope: add bundled SQLite support via the builtin `sqlite` module across `aura-runtime`, `aura-compiler`, the CLI, the language server, examples, and the manual.
- Material work completed: added `rusqlite` (`0.43.0`, `bundled`, MIT) in `aura-runtime`, implemented `sqlite_host.rs` and `std/sqlite.au` (`Connection`, `Statement`, `Transaction`, `Row`, `Value`, `Error`, positional and named parameter binding, scoped `with` auto-rollback, and typed SQLite error codes), added unit/fixture/CLI/LSP tests, added `examples/sqlite/tasks_db.au`, and documented the module in `docs/manual/sqlite.md`, ADR-0190, and `architecture_docs/55-sqlite-design-checkpoint.md`.
- Verification: `aura-runtime` sqlite (8/8) and `host_builtin` (32/32) tests, `aura-compiler` `builtin_modules` + `builtin_sources` (55/55), `sema` (597/597), fixtures (`check-pass`, `check-fail`, `run-pass`), `aura` `stdlib_sqlite` MIR and direct backend tests (2/2), `x86_64-unknown-linux-musl` check, LSP suite (190/190), `check:format`, `check:clippy`, `check:audit`, `check:doc-examples` (1,231/1,231), `check:native-binaries`, `check-aura-libraries.py`, `test:docs-site`, `docs:build`, and `check:hygiene` all pass.
- Remaining work and blockers: none.

## Archives (`zip` and `tar`) (complete)

- Target: Add pure-Rust streaming `zip` and `tar` (including `.tar.gz`) standard-library modules with extraction security rules, streaming byte and entry limits, docs, examples, and tests on branch `gemini/archives`.
- Done: Added checkpoint `architecture_docs/56-archives-design-checkpoint.md`, ADR `architecture_docs/decisions/0191-archives-zip-and-tar.md`, runtime host builtins in `crates/aura-runtime/src/archive_host.rs`, stdlib modules `crates/aura-compiler/std/zip.au` and `crates/aura-compiler/std/tar.au`, example `examples/archives/pack_and_extract.au`, manual page `docs/manual/archives.md`, and runtime, compiler, fixture, CLI, and LSP tests. Details are in `work/2026-12-02-archives.md`.
- Verification: Passed runtime archive and host-builtin tests (38/38), CLI integration tests on MIR and direct native backends (2/2), clippy, rustfmt, cargo audit, doc-examples (1,232/1,232), repo hygiene, LSP tests (190/190), native binary checks (`hello_world` 1,211,432 bytes with zero `zip`/`tar`/`archive_host` symbols), dynamic library check, and coverage (`archive_host.rs` 97.17% lines / 98.65% functions; `builtin_modules.rs` 99.35% lines).
- Remaining: None on branch.

## HTML API Docs And Package Formatting

- Target. Add an offline HTML site to `aura doc` and package settings to the
  CLI and editor formatter.
- Implementation and verification. [Work note](2026-12-02-html-docs-and-formatting.md)
## Agent Evaluation

The reference and seeded-bug adapters check the shared corpus. John and Claude run the agent comparison. [Work note](2026-12-02-agent-evaluation.md)

## Spec Mutation Testing

The mutation command reports edits that survive verification. [Work note](2026-12-02-spec-mutation.md)

## HTTP Uploads And CSV Throughput

- Complete. HTTP uploads use known lengths and honor framing overrides.
- CSV scans quoted and unquoted spans in bulk. The 10,000-row round trip
  took 46% less time on Linux. See [measurements](../architecture_docs/84-http-csv-checkpoint.md).
- Local checks passed. See [verification and Windows job findings](2026-12-15-http-csv.md).

## Zero-Copy Views Of Mapped Files

`view part = map[a:b]` lends an `fs.Mmap` or `fs.MmapMut` as a shared `Span[uint8]` without copying. ADR-0240, Checkpoint 75.

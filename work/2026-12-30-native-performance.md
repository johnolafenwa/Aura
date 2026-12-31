# Native Performance

## Goal

Speed up ordinary Aura programs on `codex/0.20-optimization`, starting at
`d99a2145`, the source cutoff recorded for the 0.19 preview. Preserve checked
arithmetic, ownership, evaluation order and proof obligations.

Measure the same 34 programs with the repository's checked Rust profile and
with release Rust. Aim for a median time ratio of at most 1, at least 18
wins and no program above 2. Measure direct generator reductions against
plain loops separately, with a target ratio of at most 1.10.

## Branch Result

The [final results](2026-12-31-performance-results.md) cover the
branch at `9205352f`, the broker scheduling checks and the separate
interpreter trial.

## Earlier Comparison

The [34-program comparison](2026-12-30-native-performance.csv) at
`33f5a704` measured a median of 0.815 times checked Rust and 0.823
times release Rust. Aura won 24 and 23 programs respectively. It
took 0.707 times the 0.19 cutoff at the median. Each ratio compares
the median of 11 elapsed times for the same program and input.
Lower is better. These measurements predate changes to literal key
writes, local joins and [private stacks](2026-12-31-seeded-stacks.md).

The run used Linux x86-64 on an Intel Xeon Platinum 8573C and Rust
1.95.0. The [comparison details](#comparison-after-dictionary-joins)
cover CPU affinity, variability and the loopback subset. The main
remaining gaps include the browser, SQL and the spreadsheet.
The [benchmark guide](../benchmarks/cross_language/README.md)
explains how to run both Rust profiles on another host.

## Work

At the cutoff, summing filtered squares over a million integers took
2,023 ms against 4.51 ms for a counted loop on the development machine.
The generator constructs two closures, runs iterator adapters and collects
the results into a list. The loop needs none of those allocations.

## Scalar Generator Reductions

The checker selects a direct generator argument of a builtin reduction
over a counted range or named scalar list. It uses the existing rewrite
sites and checks the clause as a comprehension. The consumer then runs
the loop in MIR. Stored generators, tuple targets, calls in the producer
and sources with observable snapshot semantics keep their adapters.

A generator finishes producing values before `sum` can report overflow.
An integer reduction with a possibly trapping producer saves the first
overflowing pair and replays its checked addition after the loop. When
`range(n)` has a checked constant upper bound, a nonnegative expression
of the index, constants, addition and multiplication can use an ordinary
checked sum. The compiler derives a prefix bound with checked arithmetic
and emits an ordinary invariant. The verifier has to prove that invariant
before a release build can remove it. More general sums can still have
runtime-checked overflow or an unmodeled result.

### Verification

- Five compiler tests cover the loop shape, first overflow, source
  locations, shadowing, rejected syntax, proved and refused bounds.
  The generator fixtures agree on both backends.
- All 44 operation probes agree with checked Rust. The two new probes
  also agree at 1,000,000 items and prove all their checks in isolation.
  Both probes use five opaque boxes in setup and five in the run, with
  zero cloned elements. The standalone program uses three instead of
  18,333,344 at the cutoff.
- The new example proves seven checks. All 33 listings on the changed
  manual and book pages pass the documentation checker.
- A local single-core comparison rotated the four binaries over 13 runs.
  Each computed 64 filtered sums, with the endpoint falling from
  1,000,000 to 999,937. The medians were 47.71 ms for the generator,
  49.18 ms for the explicit loop, 48.93 ms for checked Rust and 50.72 ms
  for release Rust. The generator and loop also agree at nine input
  sizes from zero to one million with proved checks kept and removed.
  The small differences between these times vary across runs.

## Startup And Scalar Lists

A native executable with no reachable task start runs the root coroutine
on the runtime thread. It keeps the scheduler, reactor, cancellation,
stack limits and cleanup. An explicit worker count still takes precedence.
The generated program for a task group still requests the worker pool.

A counted loop that extends a local list with copies of a single scalar
tries one reservation and a typed fill. Debug builds, other loop bodies
and programs with task starts keep the original loop. The helper returns
the number of iterations completed, zero if it declines. This leaves the
ordinary loop available for negative limits, shared storage, an unexpected
element type and reservations over 16,777,216 items.

The cutoff object called the push helper for both the explicit loop and
a comprehension. Three runtime tests pass for all eleven scalar kinds,
normal and forced exits, and cancellation.

The explicit loop, comprehension and child-task cases agree on the MIR
and native backends. The first two native objects call the fill helper.
The child task keeps the regular append and worker pool. On this host
`strace` counts one new thread instead of five for the serial program.
`AURA_WORKERS=3` gives the runtime thread and three workers. Invalid input
still fails with `AU4006`.

A parallel run exposed an interaction between two runtime tests. A test
ending a native executable freed frozen constants while an enum test
still used one. The root-entry test runs in a separate process, like
the module constant tests. The pair passes together on three reruns.

### Nested Append Loops

The extended fill also handles existing elements, including inline
appends. An early build ran out of memory on LZW compression. A bounded
test reproduced the fault with 12 elements where five were expected.
The zero-iteration edge let the outer loop cache the old length. Plan
fills before choosing snapshots and exclude the region containing the
write. Keep the scalar loop if a snapshot is still active.

## Working Set

- A variant shares immutable layout metadata with the other values of
  its type and variant. This makes room for three words in the value.
  An expression with an operator and two child boxes fits without
  a second allocation.
- A variant with one int64 payload can share a frozen box for each value
  from 0 through 255. A list holding two copies detaches a changed
  element. The 47 enum layout tests pass, including out-of-range
  payloads, different variants, taking payloads and detachment.
- A small dictionary keeps one byte per key to skip unlikely matches.
  The candidate must pass the full key comparison. An eight-entry miss
  or last-key hit need not inspect eight strings. Tests cover collisions,
  long keys, embedded zeroes, deletion and storage changes.
- A resolved loop over `Regex.matches` using only the start and end of
  a match reads the offset pairs already returned by the host. The host
  checks the offset bounds and the loop checks parity before iteration.
  The MIR and native fixture agree with checks kept and removed.
- After optimization, the x86-64 backend hints that some data-dependent
  index selections are unpredictable. It preserves existing branch
  weights. This affects instruction choice only.

## Measurement

Run `python3 scripts/bench-cross-language.py --compare-rust --repetitions 9
--raw-json timings.json` with the compiler under test. The comparison
builds the same Rust source twice with the pinned toolchain. It checks
the small input, rotates all three binaries, checks every output and saves
the samples. An incomplete run has no totals. The existing three-language
mode and the benchmark inputs stay unchanged.

All 12 harness tests pass. The 34 check inputs agree with the manifest in
the branch and both Rust profiles. Timing is noisy on the shared host.
Track simultaneous cutoff samples separately from the three-way comparison.
The server programs depend on runtime scheduling. A serial exchange is
not a measure of saturated throughput.

## Lookup Costs

A direct call can borrow the bytes of a formatted integer from a 32-byte
stack buffer. The prefix can take up to 12 bytes. The compiler checks every
use, including uses in a result-returning call. An escaping string still
gets storage of its own. The native and MIR fixture covers both signed
limits, a Unicode prefix and a returned error. At 50,000 operations this
saves 100,000 boxes in the ledger and 50,000 in the LRU cache.

An integer key or a string of up to eight bytes can use a 16 KiB
shortcut table once a dictionary reaches 256 entries. Each candidate
holds a short tag and a 16-bit slot number. Packing
discards the table. A hit requires key equality. A miss still goes through
the keyed index. Both the sequential search and the
candidate table require unique keys. The collection and formatting tests
pass, including duplicate keys and stale slots after deletion. A borrowed
short key in an eight-key dictionary reads one candidate in the
regression test. The runtime suite passes all 1,955 tests.

In a 15-run sample on one core, discarding the table after packing cut
LRU time from 42.52 to 38.08 ms. The same build took 23.48 ms in the
ledger against 28.88 and 29.01 ms for checked and release Rust. Timing
samples for the whole suite remain the basis for any overall result.

The 33 focused compiler tests pass. The broader compiler run found a
test that required two closures for an immediately consumed generator.
It now checks that case and a stored generator separately. The example
walk passed on its own with the repository's hosted budget.

## Experiments

Keeping four integers inside a nested list saved its first allocation.
A 19-run comparison at the suite size found a 2% slowdown in the
spreadsheet. Repeats on another core and other sizes varied from a
12% gain to an 11% slowdown. Discarded the extra list form.

Prefetching nearby list boxes in optimized IR looked promising. Emitting
the hint during lowering gained 2 to 3% on SQL and lost 4 to 8% on the
spreadsheet in two comparisons. Discarded it. Asking the allocator for
zeroed pages for fresh scalar fills gained 3% on the 1,000-wide image,
but cost 3% at 1,800 and 1% at 512. Discarded that change too.

A separate experiment gave LLVM the disjointness facts for the numeric
lists in the five-body program. On one core, 21 runs took a median
20.2 ms of CPU time against 22.2 ms without that information. Checking
the storage once for the whole sequence of steps allowed the compiler
to keep coordinates in registers. A prototype took 15.7 ms against
15.3 ms for Rust in a second comparison. Neither experiment changes
the program in the benchmark suite.

## Repeated Numeric Steps

The compiler traces one call in a counted loop. Integer control and
indices must be constant at each visit and every integer operation must
fit. The trace records list reads, ordered float64 operations and writes.
A read takes the latest value written to that element. Calls with
observable effects and unresolved control keep their original loop.

A runtime guard checks each list's layout and length, exclusive write
access and nonoverlapping ranges. The original loop remains available
for every failed guard. The trace uses no unchecked alias declarations.
The compiled five-body program used 15.52 ms against 19.93 ms before
this change, 14.45 ms for checked Rust and 14.91 ms for release Rust
over 51 alternating runs on one core.

- All 34 focused compiler tests and all 1,955 runtime tests passed.
- The MIR and both native check modes agree on zero, negative and
  positive trip counts, a saved copy and the exact AU4003 diagnostic.
- The runnable fixture proves 7 of 11 checks. Its step accepts lists
  of any length, so its four index checks are runtime-checked. The
  failing fixture intentionally passes a short list.

## Integer Grids

The compiler traces one cell of a square grid in two counted loops.
Every intermediate and index has to fit for every accepted width. A
quadratic bound keeps the relation between an interior row and the last
index of the grid. A runtime guard checks both regions, their lengths
and separation, the width and the high bits of all input values. The
original loop remains on a miss. LLVM vectorizes the interior filter.

- The 37 focused compiler tests passed. The two native check modes
  matched the MIR fixture and a separate reference on 102 outputs,
  including widths from -2 to 14, signed and oversized cells.
- Both modes retained the exact AU4003 and AU4002 diagnostics for an
  intentionally short list and an overflowing expression.
- The verifier proves 17 of 35 checks in the unrestricted fixture.
  Arbitrary lists, widths, indices and values leave 17 checks
  runtime-checked. The nested loop on line 25 has an unmodeled check
  (AU5104). The guard changes none of these verification results.
- Over 21 alternating runs on one core, the 1,000-wide image took
  30.40 ms of CPU time against 40.61 ms before this change, 42.62 ms
  for checked Rust and 31.15 ms for release Rust. The CPU time fell
  by 21% at width 512 and 23% at 1,800. Release Rust was 7% faster at
  width 512.

## Recursive Variants

A variant made of one to three handles to the same enum can reuse an
identical frozen node. The compiler excludes variants with further
payload writes. The runtime checks the complete layout, frozen counts,
access codes and every child in order. Up to 16 probes in a table of
128 slots per variant keep lookup and storage bounded. Only publication
takes a lock. A full probe sequence or a race falls back to normal
ownership. Shutdown releases parents before children using the typed
variant destructor. The general value destructor copied subtrees.

At depth 14 the binary trees program allocated 29 boxes and freed 29,
against 1,600,188 allocated and freed before the change. Over 31 runs
on one core the median CPU times were 29.16 ms for Aura, 89.06 ms
before this change, 61.42 ms for checked Rust and 55.74 ms for release
Rust. The optimization helps repeated identical nodes. Trees with
distinct payloads do not have that structure.

- All 38 focused compiler tests, 1,961 runtime tests and 29
  representation tests passed. These include concurrent readers,
  collisions, unfinished payloads, a full table and shutdown counts.
- The new list-copy and consuming-match fixture proves all 10 checks.
  It and the existing shared, cross-task and typed variant fixtures
  matched expected output in MIR and both native check modes.
- The mixed-payload recovery fixture intentionally fails an assertion.
  Verification refused the assertion with AU5101 as expected. The
  fixture passed in both native modes and MIR with `--no-verify`.

## Calendar Fields

The time reader checks fixed decimal fields in pairs. A valid RFC 3339
prefix reaches the same calendar, fraction and time zone checks as the
field reader. A malformed prefix goes through that reader to keep its
error and position. Formatting uses two digit pairs for years. Only
patterns that ask for the day of year calculate it.

All 12 time tests passed, including all byte pairs, 10,000 years,
abbreviated names, malformed UTF-8 boundaries in valid strings, suffix
errors and round trips over the supported dates. On one core the first
date and time comparison gave 180.05 ms against 180.34 ms. This difference
is too small to count as a win. Further measurements include the runtime
header change below.

## Repeated Reads Of Scalar Rows

A read of a native list gets its data address, length, access code
and shape from the first 32 bytes of the box. The runtime and compiler
derive their shared offsets from the new layout. The box stays 144 bytes
on 64-bit targets. The first comparison reduced spreadsheet CPU time
from 72.46 to 63.12 ms. The results were mixed for other programs,
including a 2% slowdown in SQL and 8% in the bytecode interpreter.

A nested loop that revisits scalar rows of a local list can read their
addresses and lengths from a table. The compiler checks the outer list
and the uses of every row. A mutation or escape excludes the loop.
The runtime declines small and very large tables, shared boxes and
incompatible element storage. It rebuilds every entry on each visit to
the loop. Every index still uses the original bounds logic. Failed
guards use the actual element boxes.

With the header held fixed, 25 interleaved runs on one core gave
53.19 ms of CPU time against 60.96 ms without the row table. Checked
Rust took 30.86 ms and release Rust took 28.60 ms. Separate comparisons
at sizes 700, 1,200 and 1,800 reduced CPU time by 11%, 16% and 14%.

- All 39 focused compiler tests passed. Runtime tests checked changed
  rows, empty rows, shared outer and inner lists and mismatched types.
- The fixture and generated visits matched in MIR and both native modes.
  Both native modes report AU4003 for index -129 in a list of length 128.
- The verifier proves 15 of 18 checks in the fixture. The length of the
  list built by nested loops, the supplied indices and the accumulated
  total are runtime-checked. The test exercises those checks.

## Small Dictionary Reads And Entry Loans

A hit on a short inline string in an eager small dictionary can return
the entry directly. A write requires unique storage. The runtime still
compares the whole key after testing the probe byte. A collision,
a missing key, a shared box or a request to copy storage takes the
ordinary path. Only an infallible hit avoids the task boundary.

Over 15 interleaved runs on one core the interpreter used 262.33 ms of
CPU time against 284.58 ms before this change. Checked Rust took
309.81 ms and release Rust took 307.89 ms. The LRU cache, order book
and SQL timings stayed within 2% of their earlier times. All 1,966
runtime tests passed, including collisions, snapshots, writes, and
lookups of frozen and shared values.

## Decoded Byte Slices

A direct decoder can pass the bytes of a successful UTF-8 conversion to
the next string append. The compiler checks the entire success path,
including how it returns the decoded string. The runtime checks storage,
both bounds and UTF-8 before lending the bytes. The original call handles
negative bounds, invalid input, shared storage and every other miss.
The append still makes the destination's independent copy.

- The decoded slice fixture matched in MIR and both native modes. It
  covers UTF-8 boundaries, an empty slice, negative indexing and a write
  to the original list. Its dynamic slice bounds are runtime-checked.
  All 40 focused compiler tests and 1,966 runtime tests passed.
- SQL allocated and freed 620,048 boxes against 833,446. With 21 runs
  on one core, CPU time fell from 121.75 to 108.48 ms.
- A rotating 11-run comparison of all 34 programs gave a median time
  ratio of 1.043 against release Rust and 1.049 against checked Rust.
  The cutoff measured 1.259 and 1.166 respectively. SQL and the browser
  still exceeded twice Rust's time. Concurrent results vary with worker
  scheduling, particularly the publish and subscribe workload.

## List Elements In Contracts

Testing a four-field row with `ensures result[0].len() == 4` exposed a
loan that survived the postcondition. MIR rejected the move at return
with AU4001. Contract checks now end their own temporary loans. The
right operand of a short-circuit expression ends its loans before the
two paths join. The checker still tests the clause and captures values
on failure.

MIR ran both paths of the short-circuit check and a precondition on an
owned argument. The row program passed in MIR and both native modes,
including the build that retains proved checks. All 11 checks proved.

## Short Rows Of Variants

An unshared row of one to four boxed variants can keep the handles in
its existing list value when ownership transfers to a holder. A resize
moves the handles back to a vector. Other lists keep their storage.
A value still takes 64 bytes on the 64-bit target.

- All 1,967 runtime tests passed. The native test checks that a transfer
  keeps the actual boxes, copying yields a valid independent row, and
  growth preserves all fields. The row fixture checks a write after a
  slice and a read of both versions.
- At 10,000 rows, 19 interleaved runs cut SQL CPU time by 4% and peak
  resident memory from 17,468 to 15,288 KiB. Over 11 runs on another
  core, CPU time rose 4% at 4,000 rows and fell 5% at 10,000 and 8% at
  18,000. Small results depend on the allocation and cache costs.

## Words Across Branches

A named clone of a string in a borrowed list can keep its bytes across
branches. Every use of the list must be an immutable selection. The
named clone has one assignment, the temporary has no other user, and
the local can only feed formatting and appends. Storage without a
stable view supplies an owned string. A move into another list copies
the bytes and releases that owner.

The browser allocated and freed 2,207,505 boxes against 2,342,605 in
the previous build. A run under CPU load showed little change in time.
Tests reject mutation and uses that need the box. The fixture passed
in MIR and both native modes. It exercises negative indexing, Unicode,
an empty string and a repeated format part. Dynamic indices remain
runtime-checked. All 42 focused compiler tests passed, including
postconditions that pass and fail.

## Integer Snapshots

An int64 slice moved straight into another list can use two bytes per
element for at least 256 elements. The runtime checks the entire slice
for an exact signed 16-bit representation. A value outside that range
keeps the ordinary int64 buffer. The compact form still compares and
iterates as int64, and materializes an int64 buffer for foreign code.
It exposes no address for native scalar reads or writes. The allocation
limit is still charged at eight bytes per item.

- The unchanged diff program took 51.84 ms across 23 interleaved runs,
  against 80.88 ms for the ordinary slice with the same runtime,
  72.63 ms for checked Rust and 67.33 ms for release Rust. Peak resident
  memory fell from 88,104 to 28,448 KiB. Against the earlier branch the
  speedup held for sizes 8,000 to 26,000. At 8,000 the program still
  took 5% longer than release Rust.
- All 1,968 runtime tests and 44 focused compiler tests passed. Tests
  cover both signed boundaries, int64 extremes, late outliers, refused
  allocations, copies and widening writes. The fixture passed in MIR
  and both native modes with all 32 checks proved.

## Private Scalar Stacks

A private list of int64 values initialized with `[]` can keep its length,
capacity and buffer address in registers. The list must have both append
and final-element pop. Its only other operations can be length, emptiness,
indexing and release. A second assignment, a loan, a non-final pop or
passing the list to another function rules it out. Every execution of
the initializer clears the saved view. Growth, fallback and indexing
publish the current length before reading the header. Only a confined
int64 buffer with exclusive room enables inline push and pop.

The new fixture agrees on the interpreter and both native check modes.
It proves 14 of 17 checks. Arithmetic that depends on the values of
popped elements stays runtime-checked. A separate test reused a growing
stack four times at each of twelve sizes and mixed positive and negative
indices. All runs agreed. The empty pop and index 5 after shrinking to
five elements both report AU4003 and the correct current length. All 45
focused compiler tests passed.

A local test filled a stack with 1,024 pairs, popped and subtracted each
pair and repeated 12,000 times. Over 25 alternating runs the median fell
from 49.29 ms with eager length stores to 23.06 ms with deferred stores.
The VM spent 33.34 and 32.92 ms respectively over 21 runs, against
31.86 ms before either implementation. These exploratory measurements
overlapped a compiler build. The VM result needs a separate investigation.

## Passing Split Parts To Methods

A loop over split text can pass an owned copy of a part to a method
as its address and byte length. The method may check its byte length
and move the text into a string list. The list copies the bytes at
append. The split loop holds its input through the call, even after
releasing a temporary it made for a part. Other calls use the ordinary
owning method.

The split fixture checks a skipped part, Unicode text, the resulting
list after the walk and an ordinary call with a literal. The interpreter
and both native modes agree. The fixture's two checks stay at runtime.
The verifier does not model the byte length and cannot infer the list
length after the method call. The code generation test also rejects
a transformation of the part and a method that prints its argument.

At size 500, the browser used 1,988,006 opaque boxes instead of
2,207,505. Each count matched the number freed. The local 15-run
comparison went from 282.59 to 275.82 ms. On the 34-program run,
the browser was still 2.04 times the release Rust time. The full
median was 1.007 with 17 wins against release Rust and 1.031 with
16 wins against checked Rust. SQL was the slowest at 2.49 and 2.60.
These development numbers include six scheduler-sensitive workloads.

## Short Text Variants

A variant whose only field is an untagged string up to eight bytes long
can share an immutable copy of the string and its enclosing variant.
Each variant layout holds at most 256 pairs. A first observation records
a hash. A later observation checks the full bytes before reusing a pair.
A collision, a full set of eight probes or a mutable shared input can
take the ordinary path. The program frees nodes before their strings.

Cloning a frozen string can return the same handle. Appending detaches
the copy. A confined dictionary can read an immutable key in place.
Letting frozen keys take the shared-key path cost the interpreter about
22 percent in a local test. The fast path still rejects mutable shared
keys and shared maps.

The new fixture proves all seven checks. Both native check modes and
the interpreter agree. The lookup probe used 9 boxes instead of 142
for 128 reads. A second probe used 6 boxes instead of 109 for 100
clones. Both freed every box. All 1,971 runtime tests passed, including
byte equality, embedded zeroes, concurrent publication, extraction and
mutation of a copy.

## Grouped Modular Arithmetic

A loop that only computes `state = (state * a + value) % m` over a
scalar list can reduce eight values at once. The compiler requires
positive constants, derives the eight coefficients and checks both
the scalar intermediates and the grouped sum against the int64 limit.
The native loop checks the list view and the starting state. It checks
the elements too when their type leaves the upper bound open. On a
miss it replays the remaining work from the first unprocessed element.
A partial group always uses the original loop. The optimization excludes
debug builds, freestanding programs and loops that need task safepoints.

Within a block, a floor remainder by a positive constant survives a
shift by a whole number of moduli. The shift must fit for every possible
remainder. The original checked addition or subtraction stays in place.

The 49 focused compiler tests passed. The fixture proves 14 of 15 checks.
The integer addition with an unrestricted element fails verification and
stays runtime-checked. All 476 generated cases matched the interpreter
and Python in both native check modes. These cases included negative
seeds and elements, short tails and failed guards after complete groups.
The overflow probes reported AU4002 with the original operands. A further
280 shift tests covered negative dividends, both int64 limits and a
modulus large enough to overflow the addition. The generated wrap
function uses one remainder instead of two. Its four checks proved.
The argument index in the test driver depends on unmodeled `sys.args`.

## Isolated Comparisons

These are development measurements of the unchanged benchmark inputs.
The harness pins the process to CPU 0, rotates execution order, compares
the output at the check and timed sizes and takes the median wall time.
Rust uses the repository's cross-language and release profiles. The
earlier Aura build is `51a13674`. The later one is `d45fdca9`.

| Program | Runs | Earlier ms | Later ms | Rust checked ms | Rust release ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| SQL | 15 | 105.05 | 88.51 | 41.62 | 41.53 |
| Interpreter | 15 | 252.01 | 250.50 | 318.67 | 289.80 |
| Markdown | 25 | 62.93 | 49.18 | 56.44 | 56.31 |
| Image filters | 25 | 31.60 | 23.28 | 43.03 | 32.55 |
| Spreadsheet | 25 | 58.50 | 54.15 | 30.91 | 29.45 |

The interpreter took 297.22 ms with string sharing and the old lookup.
A separate SQL experiment omitted the capacity read on a path that
requires boxed elements. It took 89.15 ms against 87.20 for an identical
rebuild with the read. The branch keeps the original check.

## Short String Lists

The branch keeps the ordinary representation of string lists. An experiment
used 16-byte slots for strings of up to 15 bytes and switched to general
storage on a longer value. The storage tests covered growth, snapshots,
sorting, non-ASCII text, embedded zero bytes and the switch on assignment.
A test caught a stale string view after the switch. All 1,975 runtime tests
passed after the correction.

That experiment cost more than it saved. In 19 paired runs SQL took
96.19 ms against 96.67, the browser took 300.52 against 289.29 and
regex scanning took 645.46 against 600.18. I removed the experiment.

## Private String Joins

An empty local string list can build the final text as the program
appends parts. The compiler requires one join with a literal separator
followed by release of the list. A read, a second assignment, a second
join, a loan or another mutation retains the list. The builder receives
the bytes of both owned and borrowed parts. It remembers whether an
empty part has already arrived. A size error waits until the join.

The object tests failed before the optimization. They cover a dynamic
separator, escapes, reads, a second join and mutations. The fixture
`private_string_joins.au` proves 14 of 14 checks. It and three related
fixtures agree on MIR, native and native with `--keep-proved-checks`.
A separate probe appended three 32 MiB strings. It returned early without
an error and reported AU4005 when the join ran, on all three paths.
The native runs freed all seven boxes on return and all six on error.
All 1,972 runtime tests and 31 representation tests passed.

In 21 paired runs on CPU 0, Markdown took 44.05 ms against 50.97 and
used 235,762 boxes against 272,149. Checked Rust took 58.26 ms and
release Rust took 58.92. The browser used 10,332 fewer boxes, with
mixed timings. It took 285.91 ms against 292.63 on CPU 0 and 277.84
against 265.41 on CPU 4. Word counting took 724.96 ms against 510.60
on CPU 0 in 11 runs. A separate 15-run comparison on CPU 4 took
233.17 ms against 256.26, with median peak memory of 32,352 KiB
against 38,780. These builds also included a local index arithmetic
experiment. The full suite is the comparison for the branch.

## Character Runs

For ASCII text the runtime can scan a nonempty greedy run of a character
class, with an optional second run, using a membership table. The syntax
tree comes from `regex-syntax`, already used by `regex`. Each compiled
pattern caches its plan on first use. A failed run skips only a prefix
too short to match. The optional tail accepts zero characters, so it
never requires backtracking into the head.

Count, match offsets and split can use the scanner. Captures and
replacements still use the regex library. Non-ASCII inputs, anchors,
patterns that can match an empty string, lazy repetition and evaluation
under the builtin budget keep the general search. The match offsets pass
the same postcondition check as the general path.

The new tests first failed for lack of a scanner. They compare 13 patterns
on 4,096 short inputs each, the full ASCII range and Unicode fallback.
All 1,974 runtime tests passed. In 17 paired runs on CPU 4, regex scanning
took 478.62 ms against 614.17. Checked Rust took 306.03 ms and release
Rust took 304.20. Both input sizes matched the Rust output.

## Grouped Row Storage

After a short row of variants moves into a collection, the thread
remembers its element type. It takes up to 64 empty blocks together
for subsequent lists of the same type. A group contains storage only.
Each list enters the task's ownership ledger when the runtime makes it.
A different element type uses the ordinary allocation path. A thread
drops its unused blocks on exit.

The new test first failed for lack of the reserve. It builds 160 rows,
checks the ledger after each insertion, and checks that string lists leave
the reserve alone. All 1,975 runtime tests passed. On 5,000, 10,000 and
20,000 rows, each process freed every box it allocated. Counts fluctuate
slightly even across runs of the same executable.

In 29 paired runs on CPU 4, SQL took 85.18 ms against 87.15. Checked
Rust took 41.60 ms and release Rust took 41.30. On CPU 0, 15 paired runs
took 100.74 ms against 113.61, with 48.39 for both Rust profiles.
The browser took 268.54 ms against 264.21 on CPU 4 in 11 runs.

## Private Split Results

When a function splits once at a nonempty literal and only tests,
moves and destructures the result, the native code carries two string
handles. Both are null on a miss. Empty halves have real boxes.
A second assignment, a dynamic separator or another use of the pair
keeps the ordinary tuple. Both paths use the same separator search.

The new fixture used four tuple extractions before the change. The
generated code now calls the pair helper twice and extracts no tuples.
The fixture proved all three checks and agreed across MIR and both
native modes, including an empty half and a multibyte separator.
The runtime tests cover both halves and a miss. All 31 representation
tests and 52 focused compiler tests passed, including one experiment
removed below.

On 500 pages, the browser allocated 5,520 union payload boxes against
75,588 and 1,891,499 total boxes against 1,973,070. The counters recorded
as many frees as allocations. On CPU 4 the browser took 260.62 ms against
282.08 in 19 paired runs. Checked Rust took 131.10 and release took 133.54.
These timings include an experimental index optimization on the branch.
The comparison with that optimization disabled took 263.76 ms against
256.89 in 17 runs.

We discarded a separate change that removed checked additions and
subtractions next to successful scalar reads. It removed 18 operations
from the virtual machine, but the machine took 34.76 ms against 33.61.
Graph paths, SQL and file I/O also slowed down. Each comparison used the
same compiler and runtime with just that optimization switched off.

## Integer Dictionaries

An empty, unreserved dictionary populated through the native two-integer
assignment keeps ordered pairs of words. Consecutive keys need only a
checked offset. A gap or reinsertion builds the usual keyed hash index.
Deleting leaves a hole. Once holes outnumber live entries the map packs
them. A generic read materializes ordinary entries once. A later write
uses those same slots. The writer checks again after taking an exclusive
borrow in case the last other reader materialized its snapshot.

The tests first failed on missing storage and on the missing exclusive
borrow check. They cover copies, concurrent observation, mixed reads,
full-width keys, replacement, deletion, compaction and insertion order.
The runtime suite passed 1,979 tests. The additional snapshot check
passed among 58 focused tests. Four dictionary fixtures agreed across
MIR and both native modes.

In an isolated probe, insert 200,001 keys and read five permutations
using index `(j * 311 + pass) % 200001`. XOR every result. Start with
an empty dictionary for compact storage. For ordinary storage, start
with one literal entry and delete it before filling. Every run printed
200000. With keys equal to their index, the medians over 11 runs on
CPU 4 were 25.11 and 173.91 ms. Multiplying each key by 997 gave 102.47
and 172.40 ms. Peak resident memory was about 12 and 31 MiB. Two builds
were active on other cores. The fixed-input probes proved all 12 or 14
checks. The initial argument-driven probe left argument indexing
unmodeled and addition runtime-checked because a lookup can return any
int64.

With the same program objects and only the runtime relinked, SQL took
85.20 ms against 98.18 over 23 runs. Reversing the build order gave
80.10 against 83.93 over 25 runs. LZW took 56.58 against 55.47 and
53.68 against 52.68. Its small, sparse maps need a separate look.

## Case Conversion

A read-only case conversion accepts a string view. A conversion followed
by the release of an owned local or temporary takes that reference.
Only one confined owner allows an in-place edit. Shared strings keep
their original contents. Unicode conversion keeps the checked expansion
and contextual mapping. Editing a box refreshes the cached byte view.

The new tests first lacked the runtime operations and the generated
code called the boxed operations. The focused tests passed for 21
runtime cases, 53 compiler cases and 31 representation cases. Five
fixtures agreed across MIR and both native check modes. The new
`owned_text_edits` fixture proved its contract. An older fixture,
`str_params_travel_as_words`, asserts a bound on the length of an
uppercase string. The verifier does not model that mapping. It reports
AU5104 and AU5151. The build with `--no-verify` kept the assertion at
runtime and matched MIR.

For 500 browser pages the change removed 150,398 boxes and 97,330
clones. All 1,741,101 remaining boxes were freed. With the same runtime
and 19 paired runs on CPU 4, median CPU time was 222.15 ms against
223.47. The spreadsheet took 46.65 against 48.69, and SQL took 78.32
against 81.28. Small differences can reflect code layout.

We also tested keeping one empty buffer from a private list of 8 to 256
strings for the next list. The browser took 258.26 ms against 250.58.
SQL and word counts changed by less than one percent. We dropped the
buffer cache.

## Sparse Integer Lookups

A sparse integer dictionary with 256 to 65,535 slots checks the same
4,096 hints as the general dictionary. A hit needs a tag match, a live
slot and the entire key. A stale hint after clearing or removing a key
falls back to the keyed index. Larger dictionaries drop the hints.
The red test lacked the new storage. It covers a collision in both the
bucket and tag, deletion, reinsertion and clearing. All 1,982 runtime
tests passed. Another test that crosses the slot limit and packs the
table passed with 59 other dictionary tests.

With only the runtime relinked, 27 paired runs on CPU 4 gave LZW
46.88 ms against 52.44 and SQL 78.74 against 81.61. LRU, the browser
and word counts were about 3% slower despite using string maps. In
the 200,001-key probe, compact storage took 11.14 ms for consecutive
keys and 66.12 ms for sparse keys. The corresponding general maps took
108.05 and 117.33 ms.

All four executables matched for the checks and full inputs of all
34 programs. Eleven rotating runs gave a median wall time ratio of
1.003 against release Rust and 0.988 against checked Rust, 17 wins
each. The same run measured 1.301 and 1.104 at the cutoff. SQL and
the browser still exceeded twice Rust's time. The broker and key-value
server results changed sharply between runs. Treat their scheduler
results separately from CPU improvements.

## Read Decoded Text In Place

A local string can borrow a successful UTF-8 decode from a private byte
list. The compiler checks every path from the decode to the string's
release. A use or release of the byte list in that window disqualifies
the borrow. A recursive decoder keeps its entry checks. A bad slice or
invalid UTF-8 takes the original call, including its error handling.

A literal prefix, suffix or substring test can read a view. A strip
returns an owned result. A trim can lend its result only when the read
finishes before the receiver's original release.

The first tests lacked the view operations and the object still called
the boxed decoder. A task start disabled the read even for a private
list. A second case copied the string once per trim. Both cases have
regression tests. All 23 focused runtime, 61 compiler and 31
representation tests passed. Four fixtures and 500 lines of Unicode
output agreed across MIR and both native check modes. All three modes
reported AU4003 at the same slice for a start of -7. The verifier
proved four of five checks in the decoder fixture. The unrestricted
slice endpoint keeps its runtime check because it can be negative.

A 500-page run made 500 boxed slice decodes against 208,227 and
1,528,325 boxes against 1,741,101. Both runs freed every box. With the
same runtime and 21 paired runs on CPU 4, median CPU time was 265.84 ms
against 268.96 for the browser, 53.78 against 56.30 for the spreadsheet
and 94.07 against 90.38 for SQL. The allocation change buys little
browser time by itself.

We also tried folding repeated header tests in SQL's generated code.
In 25 runs the original took 77.37 ms, the best variant 75.41 and
reoptimizing the same code without a change took 75.59. Combining the
changes took 77.42. We dropped the experiment.

The SQL regression involved 213,398 extra boxed decodes. The conservative
recursion graph treats even a string literal that names a function as
a possible escape. A regression test printed the decoder's name and lost
the optimization. The native compiler accepts that decoder when its
entry only slices and decodes, and the remaining blocks only unpack or
return values. An actual recursive error arm still needs the entry
check. Both tests passed with 61 other focused compiler cases.

## Private Rows Of Records

A private list of append-only rows of plain records can own two buffers.
One keeps offsets and lengths. The other stores whole records, with a
free list for each size of block. The compiler checks a row selector
before evaluating the appended expression. An iterator can borrow a
row only while no control path changes, releases or exposes the table.
A shared source, an escaping row, a different list operation or a program
with tasks uses ordinary lists.

The runtime test first failed to find the table operations. The original
object called the per-list append. The new tests cover negative indices,
growth, wide records, empty rows, invalid selectors at both signed
limits and five refused uses. All 62 focused compiler tests passed.
Four fixtures and six programs agreed across MIR and both compiled
modes. The generated code used the table in all twelve builds of the
six programs. A bad row index reported AU4003 before a function call
that prints and divides by zero. A valid index printed and reported
AU4004 instead. Both matched the original native diagnostics.

The compiler proved 6 of 12 checks in the private row fixture. The
bounds of the constructed rows and the multiplication in the walk
remain runtime-checked. The verifier does not model the sum across
a list traversal and reports AU5104.

Across 19 paired runs on CPU 4, graph paths took 286.02 ms of CPU
against 310.31. Checked and release Rust took 214.39 and 217.47.
Peak resident memory fell from 98,864 to 62,728 KiB. Both Rust
profiles used 66,316 KiB. At 200,000 nodes the program created and
freed 12 boxes against 200,012. A profile still attributed 11% of
samples to per-record appends.

## Grouping Records In Two Passes

For a loop that only appends adjacent scalar fields to a row chosen
by an int64 field, the compiler can ask the runtime to count records
per row, allocate storage once and copy the records in source order.
The original loop starts at the number of records copied. A different
input layout or an earlier append leaves the cursor at zero. Each row
keeps the capacity that ordinary appends would have given it.

This requires a private table. The compiler checks the loop body, field
types, layout offsets and all uses of the loop temporaries. The runtime
checks the source layout and every row selector. Negative selectors
count from the end. The first invalid selector reports the original
position. The count pass changes no visible value.

The red tests lacked the grouping function and emitted only individual
appends. Three runtime cases passed, including four widths and a bad
key in the middle of the source. All 63 focused compiler tests passed.
Two fixtures and ten additional programs matched MIR with and without
proved checks. A different key position, a single field, repeated
grouping, a pre-filled row and both invalid index directions exercised
the new call. An effect, a filter and a different field order kept the
ordinary loop. The new fixture proved 12 of 17 checks. The dynamic
row indices and the product remain runtime-checked. As in the first
row fixture, the sum across a list traversal reports AU5104.

In 19 rotating runs on CPU 4, graph paths took 182.01 ms wall time
against 323.43 with per-record appends and the same runtime. Checked
Rust took 217.02 and release Rust 211.67. Peak resident memory was
55,648 KiB against 62,764 with incremental growth and 66,316 for
both Rust profiles. All outputs agreed. The SQL decoder fix restored
the immediate append path, with 384,431 boxes allocated and freed
against 597,808 during the regression.

## Immediate File Writes

A short integer f-string passed straight to `try file.write_all` can
use the caller's frame. Each number has room for 20 bytes. The pass
bounds the whole result at 128 bytes and reserves the formatter's
scratch space. Any string that can escape keeps its owner. A buffered
write copies the bytes before the frame is reused. A blocking write
owns its input. The usual `try` path still propagates the error and
runs intervening releases, including the last use of a file.

- The initial object used the general formatter and boxed writes.
  An object test also caught the last-use release after a closed write.
  All 64 focused compiler, 1,988 runtime and 31 representation tests pass.
  Four fixtures agree under MIR and native builds in both check modes.
- 36,000 mixed Unicode and signed records matched an independent
  1,960,447-byte reference. A final write returned `io.Error.Closed`.
- At 300,000 lines, file I/O used 64,563 runtime boxes against
  364,562 with the prior code generator. The result was identical.
  Over 23 interleaved runs on CPU 4, median CPU time was 245 ms
  against 252 ms. Elapsed time was 263 ms against 258 ms, with
  231 ms for release Rust and 245 ms for checked Rust. This establishes
  an allocation reduction. Filesystem timing remains variable.

## All Programs After Grouped Rows And File Writes

Eleven interleaved runs per binary compared the 0.19 cutoff and this
branch at `969dbcb8` against both Rust profiles. The 28 single-core
comparisons used CPU 4. Six concurrent workloads used the available
CPUs. All check and timed outputs agreed.

| Rust profile | Cutoff median | Branch median | Branch wins | Worst |
| --- | ---: | ---: | ---: | ---: |
| Release | 1.262 | 0.968 | 19 | 2.163 |
| Overflow checks | 1.127 | 0.974 | 19 | 2.070 |

The single-core medians were 0.985 and 1.014. SQL was the only program
over 2 in either comparison. The browser reached 1.942 and 1.891.
Concurrent results depend on the scheduler.

## Unread String Initializers

An owned string initialized with a literal and immediately released
without a read can stay empty. A read, a field target, a loan or a
conditional overwrite needs the original assignment. The initial
object materialized the literal before both arms replaced it. The
compiler test checks the missing and the necessary calls. A trial on
the SQL loop measured 84.7 ms against 85.4 ms for the same LLVM pass
pipeline with the initializer. This small difference needs no speed
claim.

## Private Fixed-Length Lists

A local int64 list initialized by one literal and used for indexed
updates, indexed reads and length queries can keep the scalars in the
caller's frame. The compiler caps the extra space at 512 bytes per
function. It writes every element at each execution of the literal.
A copy, another assignment, an alias or growth keeps the list on the
ordinary path. The list can stay in the frame across task yields since
no other task can see it. A failed read or write reports the original
signed index at its original location.

- The initial object used a heap list. The isolated program used
  45 runtime boxes, then one, with no per-list allocation. The browser
  at 500 pages used 1,424,097 boxes against 1,528,325 before the change.
- The final fixture has a task case and proves 60 of 60 checks under
  strict verification. MIR and both native check settings agree.
  The native compiler tests check escaping lists and repeated assignments.
- 84 generated updates across lengths 1 through 65, three fallback cases
  and eight failures matched MIR with proved checks kept and removed.
  The failures include both endpoints of the int64 range for reads and
  writes. The focused compiler run includes the final fixture contracts.

## Appending A Moved Payload

The native compiler can keep a list in its field across an append and
the release of a variant whose only payload has moved. It checks for
the move in the same block and keeps the order of releases. A second
payload could own a resource, so that case still takes the field out.

- The object test first missed the in-place restore. It also checks
  the fallback for a variant with a second payload. All 69 focused
  compiler tests passed. Strict verification proved both checks in
  the fixture. MIR and both native check settings agree.
- The seven-row program used 19 boxes against 26. Printing the rows
  still copies seven elements. Reading the count instead used 18 boxes
  and cloned no elements. At the SQL benchmark size the native program
  avoided 11,941 pairs of field takes and puts.

## Short Key And Text Reads

A successful short string lookup in an unshared small dictionary can
return its integer directly if it fits in one signed word. The lookup
compares every key byte, including zero bytes. A miss, sharing or a
different representation uses the general operation. A membership
test can read a confined list of text values in place. A frozen string
clone and a frozen release can update their counters directly.

- The initial tests lacked the two confined reads. They check the int64
  endpoints, empty and shared lists, frozen keys, missing keys and
  embedded zeros. All 1,991 runtime tests passed.
- A 31-run comparison linked the same compiled objects with each runtime.
  SQL took 76.10 ms of median CPU time against 78.41 ms and the browser
  took 217.54 ms against 221.41 ms. The rest of the results varied.
  The first word count run regressed by 12 percent. The 21-run repeat
  differed by 0.5 percent. The least recently used cache went from
  8 percent slower to 2.5 percent faster on the repeat. These small
  changes do not establish a general runtime speedup.

## Borrowing A Field For A Method Call

An independent local receiver can borrow a dictionary or list from a
different class while updating its own state. The single argument must
be read-only and contain only scalar or string entries. The local can
hold scalars, strings and lists of these. A second argument, a receiver
with another object, a loan or an uncertain owner keeps the normal read.

- The initial cursor test copied 320 entries in 160 calls. It copies
  zero with the new path. All 32 representation tests passed before
  adding the distinct class guard. The cursor test passed again with it.
  Object tests cover both collections and the three excluded shapes.
- The SQL parser can advance while reading the engine's columns.
  A call counter measured 7,966 field copies against 27,966.
  In 31 rotating runs, the same runtime with this compiler took 76.10 ms
  of median CPU time against 81.04 ms before borrowing. Release Rust
  took 40.63 ms and checked Rust 41.90 ms. The browser took 217.54 ms
  against 124.57 and 124.39 ms. These are local measurements for two
  programs ahead of the final suite.

## String Interpolation

Plain local strings at the end of an f-string can render directly.
An earlier string keeps its snapshot before another expression can
change it. A borrowed string can also cross a calculation on int64
temporaries. Its size check stays at the original interpolation, so
it still precedes any arithmetic failure. Repeated plain uses of the
same word from a stable list can share the view.

- The first MIR test found three builders for two uses of the same
  local. It expects one. A second test showed the native compiler
  materializing a view across an independent integer calculation.
  A call remains a barrier. A previous test caught repeated uses of
  one word losing the view. All 102 focused compiler tests then passed.
- The new fixture proves 8 of 8 checks. Its output agrees across MIR
  and native code with proved checks kept and removed. It covers
  Unicode, long and empty words, a repeated read, appending to a
  string and changing it during interpolation. The word, append and
  join fixtures also agree.
- Instrumented builds removed 35,823 temporary format builders from
  SQL insertion and 67,368 from the browser's inline text function.
  These counts measure calls avoided, not elapsed time.

## Compact Dictionary Hits And Misses

Sparse word dictionaries can keep a short key and its value in a
single 64-bit entry. The key is a nonnegative integer below the
int32 maximum and the value must fit in int32. Other keys use the
ordinary index. Replacing a different key or storing a wide value
marks the bucket as incomplete. Only a complete bucket can show
that a key is absent. Updates, deletion, packing and clearing all
maintain that rule. The index still owns all the slot numbers.

- The first test lacked the compact lookup. It checks collisions
  between two small keys, copies, wide values, updates, clearing and
  deletion. All 59 collection index tests passed.
- The buffer starts at 8 KiB for 256 entries and grows to at most
  128 KiB. It replaces the 16 KiB array of slot hints for this
  representation. Dense dictionaries use neither buffer. The first
  insertion past 65,535 slots drops the cache.
- With the same object files and 31 rotating runs, LZW compression
  took 45.00 ms of median CPU time against 50.62 ms, 39.71 ms in
  checked Rust and 37.81 ms in release Rust. Peak resident memory
  was the same at the resolution of this run. A separate comparison
  combining the dictionary and interpolation changes measured SQL at
  76.75 against 76.47 ms and the browser at 248.02 against 238.89 ms.
  Fewer temporary strings alone did not predict the timing.

## Reading A Sorted Copy By Position

A private copy of a list of records can keep its original storage
when a keyed sort leads only to read-only walks. The compiler follows
the copy, sort and release across control flow. The key function still
runs in source order. The runtime returns the same stable permutation
that a normal sort uses. Walks read one position per step and check
the translated index against the original list. The order has the
same lifetime as the sorted copy.

- Before the change the regression test called the in-place sort.
  The new test checks the call to the helper that returns positions.
  Mutation, aliases, two sorts and inconsistent branches keep the
  ordinary sort. The helper checks the key count in both cases.
- Strict verification proved all four fixture checks. The MIR interpreter
  and native builds with proved checks kept and removed agreed on its
  output. A separate 32-check program exercised early returns, repeated
  sorts, strings, duplicates, empty inputs and mutation. The three
  runs agreed on all 2,828 lines.
- For 10,000 records the box count fell from 50,014 to 40,015.
  All boxes were freed. The 100,000-record benchmark took 83.97 ms
  against 100.81 ms with the same runtime and physical permutation.
  Checked Rust took 79.75 ms and release Rust took 80.18 ms. These
  are wall medians from 31 rotating runs pinned to one processor.

## Stable Sorting In One Word

For at least 256 keys, the sorter tries to fit the key and original
position into one 64-bit word. Subtracting the smallest integer
works across zero. Short strings use a zero-padded big-endian word
only when it holds the entire string and the last byte is nonzero.
The empty string sorts first in ascending order. Every discarded
bit must be constant across the input. Reverse order complements
the key and leaves the original position alone. The usual comparator
handles wider keys and ambiguous padding.

- The initial tests failed on the missing packing operations. They
  check signed and unsigned endpoints, powers of two, duplicate keys,
  reverse order, embedded zero bytes, multibyte characters, and shared
  prefixes longer than eight bytes against a stable reference sort.
- All 1,995 runtime tests and 103 focused compiler tests passed.
- With the same program objects, the record sort took 73.42 ms
  against 85.96 ms without packing. Checked Rust took 82.93 ms and
  release Rust 81.94 ms. These are medians of 31 rotating runs on
  CPU 4. All four outputs agreed with the expected checksums.

## Comparing Borrowed Strings

Equality and inequality can compare borrowed list elements directly
from their bytes. The compiler keeps a read in the same block through
a second read and integer calculations of its index. Calls, mutation
and a second use of the result rule out forwarding the first read.
Each bounds check stays at the original read. A temporary owner from
a slow read stays live until the comparison finishes.

- The initial code test found six calls that boxed views in the
  generated program. The new fixture proves all nine checks. The two
  native modes and MIR agree on the results. In release mode it makes
  two boxes and zero clones, against 30 boxes and 28 clones.
- Eight further programs proved all 60 checks. They covered multibyte,
  empty and long strings, calls between reads, a literal on either
  side and comparisons against a parameter. All three modes agreed.
  All 107 focused compiler tests passed.
- For 100,000 records, the sort makes 99,999 byte comparisons and
  no calls to box views, against 193,748 such calls. At 10,000
  records it uses 20,017 boxes against 40,015. Both runs freed them
  all. The full suite and both generator programs compiled.

## One Scan For Several Split Fields

A split at one ASCII byte can save the byte ends of the requested
prefix on the stack. The helper scans through the highest requested
index and returns the number of positions it wrote. Native code still
checks each index at its original read. A short result reports the
exact length. The first field is always present, even for empty text.

The compiler accepts two or more reads with constant indices from
zero to 15. It reserves at most 1 KiB across all such splits in a
function. A single read, a wider separator or an index outside that
range uses the per-read search.

- The initial tests lacked the helper and showed repeated calls to
  the per-read search. The runtime test compares every prefix through
  16 fields with the standard split operation. It checks both ends
  of the output buffer, Unicode, empty fields and a long input.
- All 1,996 runtime tests and 107 focused compiler tests passed. The
  existing split fixture and 12 extra programs agreed with MIR and
  the preceding native compiler in both check modes. Four intentional
  failures preserved partial output, exit status, AU4003 and the exact
  location. One prints four fields before requesting field 15 from a
  list of length 15.
- With 21 rotations on CPU 4, the median CSV time fell from 152.92
  to 140.57 ms. The preceding sort experiments also held up in 31
  rotations. The original, permutation, packed and borrowed versions
  took 110.39, 87.42, 76.09 and 70.17 ms. Checked and release Rust
  took 88.18 and 84.97 ms. The harness compared every result.
- In the 15-run stream I/O comparison, the median rose from 390.62
  to 402.69 ms. This workload also compresses and authenticates the
  file. Recheck the effect with isolated short fields.

## A Split Within A Field

When a field is a view of stable text, a second split can use its
bytes. The compiler checks the longer lifetime against the original
string and any backing list. It delays the release of the owner to
the last read. If the parent needs a real list, the child falls back
too. A change to the source, a read outside the block or a further
level of nesting can still need a list.

- The failing code test found a list allocation in a date field.
  Two calls use five boxes against seven. The split fixture passed
  in both native modes and MIR. Sixteen more cases matched MIR output
  and matched the previous native output, errors and status in both
  modes. Two missing fields retained AU4003 and the list length.
- All 116 focused compiler tests passed. All 34 programs and both
  generator probes built. CSV on 10,000 rows made and freed 31,558
  boxes against 41,558. The same 21 rotations put CSV at 111.01 ms,
  down from 140.57 ms. Checked and release Rust took 117.31 and
  121.03 ms on the same input.

## Full Comparison After Nested Splits

At `aecffadf`, all 34 programs agreed with the expected check output.
All four implementations produced the same output on each timed input.
The run rotated their order for 11 repetitions. It used CPU 4 for the
28 workloads including the browser. The other four loopback programs,
task pool and stream I/O could use the available cores. The times include process
startup. A ratio below 1 means Aura finished sooner.

| Rust profile | Cutoff median | Cutoff wins | Branch median | Branch wins | Largest branch ratio |
| --- | ---: | ---: | ---: | ---: | ---: |
| Checked | 1.154 | 10/34 | 0.928 | 21/34 | 1.772, SQL |
| Release | 1.284 | 10/34 | 0.934 | 21/34 | 1.757, browser |

Excluding all five loopback programs, including the browser, gives
19 wins in 29 against both Rust profiles. The median ratios are 0.904
and 0.926. The geometric means are 0.968 and 0.999. Scheduler choices
matter for network results. The 28 programs pinned to one core give
17 wins in each comparison.
Their median branch time divided by the cutoff time is 0.778.
The branch was faster on 25 of those 28. JSON, regex matching and
ray tracing need a second look. Several wins also lie close to parity.

## String Keys And List Replacements

A string cloned only for a write into a string list or as a key in
a dictionary of int64 values can travel to the store as borrowed bytes.
The dictionary can calculate a scalar value first. A call or a change
to the source disqualifies the copy. The list helper copies the bytes
before releasing the old element, even if they come from that element.
Removing a key held as bytes can use the same view when the result is
discarded or matched. A remove that returns a full Lookup keeps it.

- The code tests initially found boxed stores and removals. The runtime
  also lacked a replacement helper. New tests cover a shared list,
  replacing a long string with itself, a negative index, a union that
  needs conversion and a dictionary value that calls out.
- The fixtures proved 10 and four checks. Their outputs matched MIR in
  both native modes. The dictionary fixture made nine boxes and no
  clones against 19 and 10. The list made five boxes against eight.
  It kept all three requested copies. All 1,997 runtime tests and 118
  focused compiler tests passed.
- Seventeen extra cases matched MIR output and both preceding native
  modes, including errors and exit status. Out-of-range indices 3 and
  -4 gave AU4003 for length 3. Dividing by zero while calculating a
  dictionary value gave AU4004 at the same expression.
- The LRU cache made and freed 13 boxes for 10,000 operations against
  8,895. It made 4,300 clones against 10,888. With both versions linked
  to the same runtime, 39 rotations on CPU 4 took 35.18 ms against
  40.16 ms. Checked and release Rust took 24.59 and 24.72 ms.
  CSV took 111.22 ms against 119.88 ms in 15 rotations.

## Reusing Compact JSON

In 19 isolated rotations, JSON took 170.83 ms against 166.47 ms at
the cutoff. The profile pointed to the second serialization. A parsed
JSON document already keeps the source bytes on its immutable tape.
The writer can copy them for a compact dump of the root if it would
produce those exact bytes.

The parser checks for whitespace outside strings, key order, escapes
and integer spellings. Strictly increasing keys also prove uniqueness.
The writer checks floats with the same formatter it uses to emit
numbers, including the token boundary. An integral fraction, an
exponent that prints as an integer and negative integer zero use the
normal writer. The copy consumes the same node and output budgets.
An indented write, a subtree, a constructed value and an input beyond
the writer's depth limit all keep the normal path.

- Two tests first failed for the missing compact source check. The
  cases compare the compact and indented results to the tree writer.
  They include escaped and non-ASCII keys, nested objects, close float
  spellings, large integers, remaining node counts and a depth limit.
- All 54 focused JSON tests and 2,002 runtime tests passed.
- With the same program objects on CPU 4, 23 rotations took 146.51 ms
  against 182.09 ms. Checked and release Rust took 132.48 and
  128.75 ms. The program checks each round trip byte for byte.

## Reusing Free Blocks During Growth

A new capture path exposed an allocator issue. Repeatedly cutting a
small buffer and growing it in place left one free larger block behind
on each iteration. Measuring with runtime counters enabled hid this
effect by changing the order of allocations.

A buffer at the end of a chunk grows in place only when the destination
size has no spare. A local spare or a returned batch from another thread
sends the request through the normal allocation and copy path. The shared
head is a hint. The allocator still takes the lock to claim a batch.

- The new regression failed before the change. The test supplies its own
  shared head so unrelated tests cannot affect its result. All 14 standalone
  tests and 18 focused runtime tests passed. The runtime suite passed all
  2,006 tests with the pending dictionary and capture changes.
- In 600,000 grow and free cycles from 64 to 128 bytes, peak resident
  memory fell from 76,116 to 1,084 KiB. Returning the buffers on a second
  thread exposed the same issue with shared spares. In 144 batches of
  4,096, peak memory fell from 74,960 to 1,728 KiB with the shared check.
- With counters off, the regex scan of 600,000 lines used 4,376 KiB
  against 78,956 KiB on the same program objects. This run measured the
  local pool change. The final build also checks the shared pool.

## Capturing Separated Runs

For an ASCII input, a pattern such as `([a-z]+)=(\d+)` can find its
first separator and read whole groups directly from the text. Each
run must be greedy and nonempty. Its separator starts with a byte the
run cannot consume. The first separator byte cannot occur inside any
run. These restrictions avoid backtracking and bound rescans. The
pattern may have at most eight fields. Unicode inputs, nested captures,
unrecognized patterns and limited builtin calls use the regex library.

The match records the byte offsets of group zero and each participating
group. Captures and replacement share the search. Both replacement paths
expand the same numeric and named references and enforce the size limit
as they append each piece.

- The regression first failed for the missing iterator. All 19 focused
  tests passed. Eight patterns each agreed with the regex library on all
  4,096 six-character inputs over a four-character alphabet, plus directed
  comparisons of failed prefixes, suffixes and overlapping candidates.
- On CPU 4, the scan took 437.55 ms against 493.06 ms in 17 rotations.
  Checked Rust took 330.66 ms and release Rust took 339.62 ms. The
  separate match program took 72.40 ms against 72.97 ms. These timings
  preceded the buffer reuse fix above.

## String Keys And Integer Counters

A dictionary filled through string keys and int64 stores can keep
the text, the count and the insertion order in one hash bucket.
Repeated updates can borrow the count in place. A write to a shared
copy detaches the table before it borrows a count. An ordinary read
of the ordered entries materializes them once. Further writes then
use those entries, preserving any slot numbers the read exposed.
Deletion repacks the order numbers when the gaps outnumber the live
entries by more than 64.

The native probe returns a scalar address only for a private table.
It distinguishes a missing key from a hit requiring the runtime walk.
The compiler uses the scalar address only for a direct int64 entry loan.
The addition still checks overflow at the original expression.

- The compiler test first failed to find the probe. Runtime tests first
  failed to compile against the missing methods. A test comparing debug
  strings of two representations now compares the ordered entries and types.
- All 119 focused compiler tests and 2,006 runtime tests passed. The new
  fixture and four related fixtures passed in the interpreter and both
  native modes. Twelve more programs agreed with the interpreter on
  output and with the previous native build on output, errors and status.
  Both directions of int64 overflow reported AU4002.
- Verification proved three of four checks in `text_word_loans.au`.
  The addition through a borrowed count remains runtime-checked. The
  verifier reports AU5104 because it cannot follow that borrow.
- On CPU 4, 15 rotations with the local buffer reuse change took 29.69 ms
  against 35.17 ms for the LRU cache and 105.71 ms against 110.73 ms for
  CSV. Word counting took 281.32 ms against 372.60 ms. CPU time for
  word counting was 274.69 ms against 332.58 ms. SQL took 79.23 ms
  against 79.46 ms in 17 rotations. The comparison used the preceding
  compiler and runtime on the same inputs.

## Checking Mixed Dictionary Operations

The full comparison exposed a regression in the interpreter. The
new representation passed individual counter and snapshot tests but
interleaving reads through a string box and assignments made an update
walk the full entry path. The interpreter took 982.69 ms against 329.56 ms
at the cutoff and 314.28 ms for release Rust. Sampling attributed 10.7%
to probing the element path and 9.0% to storing through it.

The 11-rotation run on all 34 programs had a median of 0.927 times
checked Rust and 0.988 times release Rust. It won 19 and 18 programs
respectively, with all outputs matching. The maximum of 3.13 times
release Rust fails the target. Excluding all five loopback programs
gave medians of 0.926 and 0.980. Treat this as a regression run.

Reads by a boxed string now consult the compact table before using
ordinary entries. Up to eight counters keep the text and integer
in a vector. A one-byte hint picks a candidate and the lookup checks
every byte and the length. A collision uses the full scan. Adding
a ninth key builds the hash table in insertion order.

- Both mixed-operation tests failed before the fix. They cover shared
  maps, copies, frozen strings, a hint collision, a trailing zero, a
  long key, deletion and growth. All 65 focused tests and 2,008 runtime
  tests passed. Clippy passed with warnings denied on both libraries.
- The interpreter matched Rust and the previous native binary at
  seven sizes, from 2 to 22,331. Four other programs agreed at 17
  additional sizes. The interpreter took 292.15 ms against 973.66 ms
  in 13 rotations on CPU 4. Checked and release Rust took 338.36 and
  306.90 ms. Compilation of a separate test ran concurrently, so
  check this again on an idle machine.

## Literal Replacement Chains

For two to sixteen adjacent literal replacements, the native compiler
can compose a table of what each byte becomes. Each pattern must be
a single ASCII byte and each replacement must be nonempty. A match
cannot cross a character boundary. Later replacements see the bytes
inserted by earlier ones. An empty replacement, a larger table or an
observed intermediate result keeps the ordinary calls.

The output length can only increase. Checking it before building the
result covers each intermediate limit. The runtime also checks an
oversized input with no matches. An unchanged string can share its
storage. The table is constant data and the result needs one box.

- The fixture first ran without the table call. The generated object
  now uses it. All 120 focused compiler tests passed. The fixture passed
  strict verification with no proof obligations. Its output matched
  the interpreter in both native check modes. Another 220 generated
  chains agreed across those modes and the interpreter. Expanding
  beyond the limit reported AU4005 even with a later deletion.
- A separate oversized no-match test failed, then passed with the input
  check. The 64 MiB string limit still applies on that path.
- In 19 alternating runs on CPU 4, template rendering took 273.30 ms
  against 355.95 ms before the change. Rust took 249.30 ms with
  overflow checks and 251.56 ms in release mode.

## Packing String Counters

A bucket keeps up to 18 bytes of key text with the counter and its
position in insertion order. Longer keys use an owned string slice.
Positions outside the 32-bit range use a separate full-width record.
The bucket takes 32 bytes on the test host. The layout test first
measured 48 bytes. The tests include trailing zeros, Unicode, long
keys, deletion, growth, snapshots and full-width positions.

In 19 alternating runs, word counting took 219.68 ms against 232.96 ms
and peak memory fell from 30,780 to 22,668 KiB. Checked and release Rust
took 160.60 and 167.81 ms. All 67 focused tests passed. The interpreter,
SQL engine, cache, word count and CSV aggregate also agreed with the
previous version and checked Rust at 24 other sizes.

## Testing Additional LLVM Passes

A separate experiment linked the optimized LLVM modules of 12 programs
and ran the full optimization pipeline again. It also tested a second
pass on each module independently. All outputs matched. The merged
version improved graph paths from 274 to 216 ms and bank ledger from
31 to 26 ms. It slowed the browser from 286 to 326 ms and the spreadsheet
from 56 to 62 ms. The extra local passes slowed SQL from 81 to 89 ms.
Keep the existing compilation units and pass schedule.

## Joining Through Helper Calls

An append-only list can pass through a named function and its recursive
calls. The compiler checks each mutable parameter and every place the
function forwards it. A read, a second reference, an escape or an
assignment disqualifies that slot and every caller which forwards to it.
The analysis also requires the caller's single join to have a literal
separator and immediately release the list.

An eligible caller gives the helper one private box containing the output,
separator and pending error. Ordinary calls to the same helper still
append to lists. Early returns use existing frame cleanup and only a
completed join reports a size error. A caller with local appends alone
keeps its existing string box and local status word.

- The unoptimized object and native image first lacked the builder call.
  The compiler test checks that the nested calls use the builder and
  rejects observations and replacement through the call chain. All
  121 focused compiler tests passed.
- The fixture proved all three checks. Another pair of mutually recursive
  helpers proved three checks. A size-limit probe had no proof obligations.
  Both native check modes matched the interpreter for empty parts, Unicode
  separators, shared helpers, early return and AU4005 at the final join.
- Template rendering matched the prior native build and both Rust profiles
  at six extra sizes. For 1,000 pages the runtime counted 127,009 clones
  against 233,009. Both runs allocated and freed 299,050 boxes.
- All 2,016 runtime tests and 32 representation tests passed. Clippy
  passed with warnings denied on the runtime and compiler libraries.
  In 19 interleaved runs on CPU 4 the renderer took 253.97 ms against
  266.54 ms. Checked and release Rust took 252.10 and 252.77 ms.

## Testing Row Locality

The spreadsheet's dependency table had only four consecutive pairs
among 6,249 nonempty rows at 900 input rows. A link-time experiment
copied short rows into one region, with the same descriptor table,
bounds checks and fallback. With the suite input, a heap buffer and
19 rotations, the original took 57.53 ms. Packing up to six entries
took 58.49 ms. Packing up to 64 took 61.12 ms. Other compilation was
running during the experiment. Kept the original representation.

## Whole Suite After Recursive Joins

At `90f25d86`, 11 interleaved runs per program agreed on output across
the branch, cutoff and both Rust profiles. The 34 programs took a
median 0.920 times checked Rust and 0.948 times release Rust. Aura won
21 and 20 comparisons respectively. At the cutoff the same ratios
were 1.171 and 1.209. The median branch to cutoff ratio was 0.779.
Excluding all five loopback programs gave 0.920 and 0.952, with 17
wins out of 29 for both. The network timings vary with scheduling.

| Program | Cutoff ms | Branch ms | Checked Rust ms | Release Rust ms |
| --- | ---: | ---: | ---: | ---: |
| SQL | 145.84 | 80.61 | 47.29 | 44.47 |
| Spreadsheet | 90.03 | 56.87 | 34.19 | 32.21 |
| Mini browser | 311.66 | 264.59 | 158.20 | 151.02 |
| Interpreter | 499.12 | 365.42 | 413.85 | 403.94 |
| Stream I/O | 415.81 | 533.59 | 441.76 | 422.86 |
| Ray tracer | 28.31 | 31.28 | 29.58 | 29.76 |

SQL had the largest ratios, 1.705 and 1.813. The interpreter stayed
below both Rust profiles. Stream I/O and the ray tracer need repeated
measurements to separate regressions from variability.

## Numbered String Keys

A dictionary with string keys and integer values can store one prefix
and a vector of values when the first nine keys end in consecutive
decimal numbers. It checks the prefix and the full decimal spelling.
Different spellings, gaps and deletions use the ordinary hash table.
Iteration reconstructs exact keys in insertion order.

- The first test expected the ninth consecutive key to skip hashing.
  It failed before the change. The tests cover nonzero starts, Unicode,
  leading zeros, the maximum index, deletion, snapshots and iteration.
  All 2,018 runtime tests passed. Five programs agreed with the previous
  compiler and checked Rust at 24 extra input sizes.
- In 31 rotations on CPU 4 during compilation, the ledger took 38.84 ms
  against 39.76 ms and the LRU cache took 53.89 ms against 51.07 ms.
  SQL took 136.64 ms against 132.01 ms in 15 rotations. A quieter
  repeat with 55 rotations each took 35.62 versus 40.44 ms for the
  ledger, 35.22 versus 35.48 for the cache and 86.24 versus 86.76
  for SQL. The ledger improved in both comparisons. The other two
  results vary with load.

## Counter Updates

A mutable dictionary lookup may add a literal to a counter on a hit
and insert that same literal on a miss. When the arms release the same
key, do nothing else and rejoin, the compiler requests a zero slot on
a miss. Only an unobserved, private hash table can supply it. The
original checked addition handles both cases. Small, observed and
shared dictionaries keep their existing miss behavior.

- The new test failed without the combined probe. The recognition
  test rejects differing initial values or extra work. The runtime
  test covers a live snapshot, resizing, empty and Unicode keys,
  a long key, a shared map and observation of insertion order.
- The fixture agreed in MIR and both native modes. Verification proved
  one of two checks. The verifier does not follow the mutable borrow
  through the increment. Both modes and MIR reported AU4002 at the
  addition of 3 to the largest int64.
- Word counting used 7% less CPU in 25 runs during compilation. A
  quieter repeat with 35 rotations took 225.58 ms versus 227.75 ms.
  The LRU cache moved from 33.81 to 36.87 ms even though its generated
  code contains no calls to this probe. To isolate the change, we
  compiled identical optimized word-counting IR with either probe,
  using the same runtime for both. In 39 rotations on CPU 4, the
  combined probe took 201.37 ms versus 212.23 ms.
- All 70 targeted runtime tests passed. The compiler's runtime
  interface test caught the new probe missing from its list of
  codegen helpers. The updated test and 122 others passed.

## Retaining Private Row Addresses

A walk over a private table of records can keep the bases of its two
buffers and the row count. The first access checks the index and lends
the addresses. An unsigned range test lets later reads load a row's
offset and length directly. Negative or out-of-range indices go to
the original runtime check. A new table, append or grouped scatter
invalidates both addresses. The analysis accepts a proved range fact
on the outer table alongside the read that uses it.

- The initial program lost private storage when proof removal inserted
  a range fact. The new fixture proves all 17 checks. It refreshes after
  growing either buffer and reads the last row with a negative index.
  Three fixtures agreed under MIR and both native check modes.
- The new runtime test initially failed without the window helper.
  Four targeted runtime tests and 123 focused compiler tests passed
  in the experimental build. A separate program matched 19 sizes up
  to 4,097 rows. Indices -2, 1 and both int64 limits against one row
  gave the same AU4003 message as MIR after a successful read.
- Graph paths took 209.77 ms in 21 rotations on CPU 4. The earlier
  build took 226.89 ms and the two Rust profiles took 302.65 and
  250.22 ms. Peak resident memory stayed around 54 MiB.

In a quieter repeat, streaming I/O took 443.83 ms versus 441.02 ms at
the cutoff. Its CPU time was 414.95 versus 433.60 ms. The ray tracer
took 32.35 ms against 30.49 ms on the earlier branch build, with CPU
times of 30.68 and 30.40 ms. Both need a final full-suite comparison.

## Formatting Integers And Text

For an f-string with at least two plain integers and up to one text
temporary, the native backend can pack four to sixteen evaluated
parts into the caller's frame. Each part holds an integer or a byte
range. A single helper copies them into 192 bytes of scratch space,
growing a checked string for longer output. An immediate file write
can read the completed buffer without boxing it. Formatting still
finishes before the write can wait or report an error.

- The initial code emitted neither helper. The new fixture proves both
  checks and the two formatting fixtures agree across MIR and both
  native check modes. Seven runtime tests and 124 focused compiler
  tests passed. Cases include both int64 extremes, Unicode, embedded
  zeros, growth, a closed file and AU4005 at the string limit.
- Writing 30,000 lines took 30,251 runtime boxes, down from 60,251.
  All were released. Streaming took 405.82 ms against 413.46 ms in
  21 rotations on CPU 4. An early regex comparison went the other
  way. With only the general formatter disabled and the same direct
  file writes, the scanner used 494.97 ms of CPU against 466.75 ms
  with both changes in 23 rotations. Streaming and SQL CPU times
  differed by less than 1% in that comparison.

## Recursive Enum Walks

At a recursive call, a function that only borrows its arguments may
return an integer from a terminal arm without another activation. The
compiler accepts up to three initial arms of a match. They must return
the payload, index an integer list or use the text payload as a key
in an integer dictionary. Each operation checks the actual layout.
A missing key, negative index, bounds failure or other layout takes
the original call. A contract check, side effect or different return
ends the eligible prefix. Debugging, freestanding code and functions
with task safepoints keep all calls.

- The initial object lacked the conditional dictionary read. Its test
  now also rejects effects, changed keys, arithmetic and nonrecursive
  functions. Four focused runtime and 125 compiler tests passed.
- The fixture agrees under MIR and both native check modes. Its three
  checks stay runtime-checked. An arbitrary tree can name an absent
  key or an invalid index and the sum can overflow. Nine more cases
  compared long and Unicode keys, a larger dictionary, negative
  indexing, missing keys, bounds and overflow. Each error kept its
  code, message and location and the native stack named the callee.
- In 21 rotations on CPU 4, the interpreter took 281.44 ms against
  321.19 ms without the change, 375.23 ms for checked Rust and 332.79
  ms for release Rust. The spreadsheet took 59.19 ms against 62.33
  ms, 36.63 ms and 33.50 ms respectively.

## Lengths Of Split Pieces

A local result of `Regex.split` can hold integer lengths when the
function only counts the pieces or reads a piece's length through
a shared view. The compiler checks every use before changing the
list type. The index checks, positions and loan lifetimes stay in
place. Reading the bytes, printing or changing a piece, or compiling
with source locations keeps the list of strings.

Both host operations use the same split iterator and evaluation
allowance. The new internal operation counts Unicode scalars. Its
trusted contract says that the list includes at least the final piece.
The public method and its contract are unchanged.

- The first fixture built all the strings and both new runtime tests
  failed to find the operation. The first compiler attempt also missed
  the move into the local. The new fixture proves five of five checks.
  All 26 focused runtime and 128 compiler tests passed.
- MIR and both native modes agreed on 432 length results from eight
  patterns and 18 inputs. They included empty pieces and zero-width
  matches. Indices 3, -4 and the lowest int64 on a three-piece result
  kept the same AU4003 message and location.
- The f-string buffer can also collect several distinct text
  temporaries. Each copy stays live until the last part is written.
  The file path still requires a single immediate text release. The
  multi-text fixture proves both checks and all four fixtures for
  splitting and formatting agree under MIR and both native modes.
- With both changes the regex scanner took 377.90 ms against 401.20
  ms in 21 rotations on CPU 4. Checked Rust took 328.23 ms and release
  Rust 325.48 ms. CSV aggregation took 98.70 ms against 106.41 ms,
  120.71 ms and 123.10 ms respectively. Its peak resident size fell
  from 34,724 to 31,592 KiB.

## Deferring Diagnostic Frames For Contracts

A failed assertion can build its message before the final trap.
Marking just the trap as cold leaves some of the reporting calls on
the ordinary path. Marking the block cold before its first instruction
lets eligible functions push the diagnostic frame on the failing edge.
The conditions, arithmetic checks and message evaluation stay intact.

- The initial optimized object pushed a frame on entry. The test
  checks that both a precondition and a postcondition keep their
  detailed assertion calls but use the cold entry. All 137 focused
  compiler tests passed. Optimized calendar helpers such as
  `DateTime.local_seconds` now have only comparisons and arithmetic
  on their successful path.
- The 25 assertion, contract, invariant and deferred-frame fixtures
  produced their exact expected diagnostics. The fixture builds used
  `--no-verify` so the deliberately bad calls reached runtime.
- In a 21-run comparison the CPU times of dates, SQL, CSV and the
  spreadsheet differed by less than 2% in either direction. Some early
  samples overlapped diagnostic checks. This is evidence of less work
  on the generated success path, with no clear timing win in this set.

## Whole Suite After Mixed Formatting

At `af3b138d`, all 34 programs agreed at the check and benchmark sizes
with the cutoff and both Rust profiles. The comparison rotated the
four binaries through 11 runs per program. It pinned 28 programs to
CPU 4. The four service tests, stream I/O and task pool could use
all available CPUs. Each ratio divides the two median wall times.
Each program counts once.

| Compared with | All 34 | Wins | Without five loopback programs | Wins |
| --- | ---: | ---: | ---: | ---: |
| 0.19 cutoff | 0.750 | 28 | 0.747 | 24 |
| Checked Rust | 0.908 | 22 | 0.917 | 19 |
| Release Rust | 0.920 | 23 | 0.922 | 20 |

The mini browser took 253.24 ms against 136.53 ms and 139.05 ms
for Rust. Removing loopback programs leaves SQL as the slowest
relative to both profiles. It took 76.76 ms against 144.82 ms at
the cutoff, 42.75 ms for checked Rust and 42.99 ms for release Rust.
Stream I/O took 376.58 ms against 401.67 ms at the cutoff.
The key-value server varied from 1,756 to 376 ms across runs.
Scheduler-sensitive timings do not establish a networking advantage.

## Consecutive Guarded Comparisons

When a comparison of two int64 list elements picks an index, retain
the corresponding value for the next guarded comparison. The two
candidates can occur in either order. If the first guard is false,
the second comparison still reads both elements in source order.
The analysis checks all entries to the blocks. A write to the list,
a call, a change of winner outside the assignment or a different
subscript prevents the transformation. Only the first qualifying
pair in a function changes.

- The path that tries both children and swaps in A* had six loads.
  It has five in all four optimized copies, including the two reads
  in the swap. Counting all static loads also counts the alternative
  path for a skipped comparison.
- The fixture proved all 19 checks and matched in MIR and both
  native modes. All 150 focused tests passed. A scratch runner also
  checked four orderings on 5,760 combinations with ties, negative
  indices and skipped comparisons. Five out-of-bounds diagnostics
  matched MIR, including which index fails first. Two false guards
  left an invalid initial index untouched.
- Two comparisons during compilation disagreed. A follow-up put
  the binaries on CPU 4 and the compiler suite on CPUs 0 to 2.
  In 75 pairs, alternating which ran first, A* won 54. The separate
  medians were 77.40 and 74.32 ms, with a median paired ratio of
  0.930. Two identical graph binaries gave a median paired ratio of
  0.998 in 65 pairs.

## Inlining Checked Arithmetic

The compiler can inline small acyclic arithmetic functions with
contracts, including methods on a plain record. It counts up to
24 blocks and 64 instructions, since a range test and its failure
paths use several blocks. It leaves recovery eligibility unchanged.

- The date benchmark called the same local seconds method three
  times with identical arguments. The optimized code has no calls
  to this method. The executable's text section shrank by 1,312 bytes.
- All 151 focused tests passed, including the exclusions for a
  mutable receiver, a loop and a print. The same 25 diagnostic
  fixtures matched. The full runtime suite passed all 2,022 tests
  before the next formatting changes.
- In 39 alternating pairs during other tests, the ratio for dates
  was 0.988. This result alone does not establish a timing gain.
  The method computing local days still enters and exits a diagnostic
  frame on the successful path.

## Inline Date Text

An RFC 3339 timestamp with milliseconds and a signed offset uses
29 bytes. A short Aura string can hold all of them. The formatter
writes digit pairs into a fixed buffer, then copies the result into
the value. Short layouts with fixed-width directives use the same
digit pairs. Long layouts, variable-width directives, years outside
four digits and invalid patterns keep their general paths. An active
output allowance still checks the size before rendering a pattern.

- The new test initially found a 35-byte heap buffer for the 29-byte
  timestamp. Two prototypes that appended one character or field at
  a time into inline storage were slower. The grouped writes retained
  the expected capacity and matched the output.
- All 14 time tests passed. They include 4,368 layout comparisons
  against the general formatter, 336 RFC 3339 comparisons, five
  invalid patterns and a calendar round trip for every supported day.
- The full date benchmark with only the runtime relinked won 27 of
  33 pairs on CPU 4. The median paired ratio was 0.941 in both wall
  and CPU time. Compilation and tests were active on other cores.
  Against the build before arithmetic inlining, 27 pairs gave 0.961
  in wall time and 0.949 in CPU time. Whole-suite timings should
  come from the idle comparison.

## Caller Records For Literal Contracts

A small arithmetic helper can lend the next call a link to its
callers. A failing precondition or postcondition with a literal
message and no captures enters those records, then its own, before
fetching the message. A successful call never touches the frame
stack. Functions with loops, mutable arguments, general calls or
cleanup keep the usual checks for eligibility. Recovery keeps its
own entry and error path.

- The initial object did not use the caller chain for a two-method
  call and a free function. The regression checks all three links.
  The new fixture preserves the previous output, the source location
  and all four names in the diagnostic. The deliberately invalid
  call uses `--no-verify` for the runtime comparison. In regular
  verification the helper lacks the precondition to call `Clock.read`
  and the verifier rejects the program.
- All 153 focused compiler tests and all 26 diagnostic cases passed.
  The success path of `DateTime.local_days` has no frame operations.
  In 41 pairs against the formatter-only build on CPU 4, dates won
  28 on wall time and 36 on CPU time. The median paired ratios were
  0.969 and 0.953 respectively. Tests ran on the other cores.

## Short Key Collisions

A hit on a short text counter compares the full key. On a hint
collision the inline lookup can check the remaining names, including
heap-backed keys. A miss on all eight hints can finish immediately.
The first test found a second colliding name that fell back to the
general lookup. The stored value was already correct.

- The test covers five colliding names, the empty string, a zero byte
  and a Unicode character. It removes and reinserts each name, checks
  the snapshot, tests misses and grows past eight entries. All five
  focused dictionary tests passed.
- A prototype replaced the eight hints with sixteen four-bit slots.
  The interpreter's wall time ratio to the previous build was 1.015
  for 21 pairs and 0.999 for 51 more. The simpler fix keeps the
  existing hints. These timings do not measure the surviving change.

## Integer Comparisons In Contracts

A direct build can carry two int64 operands of a failed comparison
to the reporting instruction. It still formats the left value before
the right and both before the message. Dropping the two single-use
formatting temporaries lets the call graph recognize small functions
that need caller records only on failure. The rewrite applies after
MIR validation. It changes neither the proof nor the recovery policy.

- The new fixture initially emitted no call to enter the pending
  records. Native and interpreted execution agree on the earlier
  successful output, the failed comparison, both values and the full
  chain of three functions. The intentionally invalid call uses
  `--no-verify`. Its caller does not establish the required balance.
- All 27 diagnostic fixtures matched. Six additional comparisons
  with the interpreter covered both signed limits, a failed
  postcondition, arithmetic overflow, recovery and a second trap
  after recovery. The unit test checks an extra use of the temporary,
  a general formatter and a narrower integer. Resolution specializes
  a known int64 before the pass, so that case tests both stages.
- In 41 paired runs of the date program on CPU 4, changing just
  the compiler gave a median paired ratio of 0.951 for wall time
  and 0.954 for CPU time. Other tests ran on different cores.
- All 154 focused compiler tests passed.

## Decimal Views

The runtime writes up to four unsigned decimal digits in place
when an f-string uses the caller's buffer. It uses a pair of digits
for the final two bytes. Negative and wider values keep the full
int64 formatter. The guard checks the sign before narrowing.

- The focused test first lacked a direct writer. All 20,006 values
  matched Rust's spelling without touching either guard. The existing
  prefix test covers Unicode, a zero byte and the twelve-byte limit.
- An isolated comparison compiled the two writers at optimization
  level 3 with the shared wide formatter out of line. It alternated
  both over the same 65,536 values sixteen times per measurement.
  Median ratios over 27 pairs were 0.658 for up to three digits,
  0.592 for up to four, 0.877 for signed four-digit magnitudes and
  1.015 for random full-width integers.
- Bank ledger took 0.958 times the prior wall time in 77 pairs and
  0.908 in another 125, with both bootstrap intervals spanning 1.
  Those runs also include the short-key collision change. The
  interpreter gave 1.030 in 35 pairs and 0.970 in another 43.
  Word counting gave 0.994 in 35 pairs. Whole-program results on
  this loaded machine do not isolate a reliable improvement.

## Reusing List Storage From Fields

The last release of an unlinked field can offer a scalar list to
the thread's two spare slots. A third slot can keep one text list
with capacity up to 256. The runtime drops its borrowed views first,
then its strings. It checks the type again on reuse. A live reader,
a shared buffer or a linked box prevents reuse through this path.

- The three initial cases got a fresh allocation for a short text
  list and for the scalar and text fields. The focused tests cover
  a shared snapshot, remaining readers, ledger entries, Unicode
  strings, size limits and the empty view. All 2,029 runtime tests
  passed.
- A link-time probe counted tagged constructors with storage. SQL
  reused 20,021 of 20,022 text buffers and 35,666 of 40,611 scalar
  buffers. Caching local text lists alone had almost no effect.
- SQL's paired wall time ratio was 1.010 in the first 35 pairs.
  It was 0.962 in a repeat with 101 pairs, with 63 wins and a
  bootstrap interval of 0.942 to 0.993. The template and Markdown
  programs took 0.997 and 1.005 in 35 pairs. The browser took 1.014
  in 21 pairs. Timing includes process startup on the shared host.

## String Helpers And Lists With Headers

A pure helper that formats one int64, with up to twelve bytes of
literal prefix, can write into the caller's 32-byte slot. A signed
comparison with a constant can choose between two such prefixes.
Calls, contracts, arithmetic and a computed prefix still take the
normal path. A later f-string can consume the slot through a
one-part interpolation, including after the source local's release.
Its storage lasts through the enclosing function.

A private list built for a literal join can start with literal
strings. Send each initial part to the same builder used for
appends. An initial empty string counts as a part. The code still
uses a list for computed elements, a variable separator, or any
observation of the original list.

- The first helper test showed two calls and no format slots.
  Producing the slots alone still copied them into boxes. The CSV
  wall time ratio was 0.998 over 73 pairs. A separate test found
  the copies before a mixed f-string. Passing those words on
  removed both. Two rows with calculated fields used three boxes
  instead of seven.
- A header first caused a normal list and join in both a local
  loop and a function receiving the list by mutable reference.
  Both fixtures passed strict verification and ran in MIR and both
  native modes. The decimal fixture proved two checks. The join
  fixture has no proof obligations. All six signed comparisons,
  seventeen inputs and a repeated field matched on 119 uses.
- CSV uses 1,883 boxes for 1,000 rows, down from 3,884. At the
  suite size, 43 interleaved pairs gave ratios of 0.799 for wall
  time, 0.774 for CPU time and 0.537 for peak resident memory.
  The wall time interval was 0.754 to 0.878. Markdown's 0.974
  included parity. The runs shared the host with tests.
- Discarded an extension of the guarded comparison pass to plain
  records. It agreed on 2,880 selections and five bounds errors
  but graph paths took 0.999 times the prior wall time in 73 pairs.
  The A* control used identical binaries and took 1.024.
- All 157 focused compiler tests passed.

## Joining Formatted Rows

When the only consumer of a formatted row is an append to a
private list for a literal join, the runtime can copy the formatted
bytes straight to the builder. It still formats a row after a
pending join error. An error while computing the next row must be
reported even if the function returns before joining. A short
decimal can write into the remaining scratch space when every
signed value would fit. Near the boundary the runtime checks the
actual byte count.

- The initial fixture showed three separate format calls and four
  pushes. The integrated version uses three direct formatted
  pushes. The output matches in MIR and both native modes, with
  11 boxes instead of 16. Both checks in the fixture proved.
- All 2,030 runtime tests passed. Cases include delayed errors,
  a later format failure, signed limits, empty fields, Unicode
  separators and both sides of the 192-byte scratch limit. Another
  528 results with repeated and long inputs matched MIR.
- CSV uses 883 boxes on 1,000 rows. Against the header change,
  it took 0.834 times the wall time over 53 pairs. Comparing the
  combined changes with the same compiler before the string work
  gave 0.668 over 51 pairs, with a bootstrap interval of 0.658
  to 0.715, 50 wins, a CPU ratio of 0.671 and peak memory ratio
  of 0.536. The runs shared the machine with tests and builds.
- All 158 focused compiler tests passed.

## Suite After Direct Formatted Joins

At `63697e8d`, eleven rotated runs per program matched all 34
outputs in all four builds. The 28 single-threaded cases shared
one CPU in turn. The other six could use all CPUs. Two compiler
test workers ran on separate CPUs during the comparison.

| Programs | Checked Rust | Release Rust | 0.19 cutoff |
| --- | ---: | ---: | ---: |
| All 34 | 0.881 | 0.921 | 0.789 |
| Excluding five loopback cases | 0.882 | 0.907 | 0.727 |
| Excluding task pool as well | 0.915 | 0.921 | 0.720 |

These are medians of per-program wall time ratios. Aura won
22 comparisons against each Rust profile and 29 against the cutoff.
SQL had the highest ratio to Rust, 1.75 checked and 1.87 release.
The key-value server samples fell into two groups hundreds of
milliseconds apart. The median flipped against the cutoff between
runs. The loopback comparisons do not establish a scheduler advantage.

The compiler library run at `af3b138d` passed all 3,421 tests.
A separate dispatch experiment compared three forms of the same
bytecode interpreter. The existing table took 30.36 ms against
35.68 ms for absolute addresses and 38.03 ms for a tree of branches.
The compiler keeps the original dispatch.

## The Value At A Moving Cursor

A checked store seeds a cursor at the same literal index. A swap
followed immediately by the corresponding advance preserves the
value under the cursor. The compiler walks all incoming paths to the
pair of guarded comparisons. It requires a private cursor, a unique
stored word, scalar operations and reads, and a complete swap and
advance on any path that changes the cursor. It keeps the original
guards, candidate reads, swap and all their errors. A task start in
the module disables this optimization.

The fixture first had four comparison loads. Two remain. All 16
checks proved. The native outputs with and without proved checks
matched MIR. Another 2,500 inputs with four orders, ties, reversed
candidates and signed limits produced the expected 5,000 results.
Three invalid subscripts matched the MIR errors. Shortening the
swap alone had little effect. Keeping the original word across
iterations cut the static indexed loads from six to four in each
of four A* loops, including the fallback. In 77 pairs A* won 67.
Its median paired ratio was 0.898 for wall time and 0.900 for CPU
time. The bootstrap interval for wall time was 0.850 to 0.921.
Peak memory stayed at 12,416 KiB.

## Read-Only Predicate Experiments

A probe on 10,000 rows saw 979,311 visits to SQL rows. All rows
kept their four handles inline and 897,303 visits read an already
shared age value. One experiment guarded the scalar comparison
directly. Another followed the read-only branches in optimized
code, falling back to the original function before a call or
write. The second experiment reduced the hot function from 21,152
bytes to 1,255, with the original still available for fallback.

The first timing favored the direct comparison by 22% CPU time.
That result did not repeat. Over 97 pairs each, the wall time ratios
were 1.001 for the direct comparison and 0.965 for the general case.
Both bootstrap intervals included 1. Neither experiment ships.

## Modular Prefix Totals

A loop can update a score modulo a positive constant and add
each new score to a running total with the same modulus. For a
group of eight items, sum the score coefficients of all eight
prefixes. That gives the second weighted sum. Both original
updates and both weighted sums must fit a signed 64-bit integer.
The original loop starts at the first unprocessed group on any
failed guard. A partial final group runs there too.

- The first plan test found no group. It covers both operand orders,
  a multiplier, mixed moduli, extra effects, writes and incompatible
  expressions. The arithmetic test checks the largest admitted
  inputs and each coefficient separately over seven parameter pairs.
- All 21 fixture checks proved. MIR and both native modes agreed.
  Another 4,128 results matched a separate calculation and MIR.
  These covered all four widths, lengths 0 through 42, negative
  and oversized initial states and inputs outside the bound.
  All five out-of-range additions reported the expected AU4002,
  including failure after a successful group and in the tail.
- The 161 focused compiler tests passed. Over 103 pairs, hashing
  used 0.874 times the CPU time. A repeat over 89 pairs gave
  0.898 wall time with a bootstrap interval of 0.852 to 0.911
  and 0.889 CPU time. Peak memory stayed at 12,416 KiB.

## Testing A Record Cursor

A prototype carried a two-field copy record across a swap and
kept both order comparisons. A test first saw four reads. Two
remained after the change. All 16 fixture checks proved and
162 focused compiler tests passed. Over 59 pairs graph paths
took 0.997 times the previous wall time, with a bootstrap interval
of 0.963 to 1.039. An equivalent conditional expression and a
separate experiment removing the swap reloads also gave little
change in CPU time. Dropped the record extension.

## Pairs Of Durations

A sum or difference of two durations made from signed 64-bit
milliseconds, seconds or minutes needs one box. Native code saves the
first count before evaluating the second. It multiplies each count by
its unit in nanoseconds, then adds the two signed 128-bit products.
Subtraction negates the unit of the second term. Even two products
of 60 billion and the largest count magnitude sum to less than 2^101.
The compiler checks that each operand temporary has exactly one
definition and one use, counting cleanup and loan edges. Other uses
keep the original boxes.

- The first test found separate constructors. The new fixture
  allocated and freed 19 boxes against a limit of nine. With the
  change it allocates and frees nine. All 10 fixture checks proved.
  The fixture and the arithmetic and conversion example matched
  on MIR and both native modes.
- All 3,042 combinations of units, signs and boundary counts matched
  MIR and a separate integer calculation. A mutating count expression
  preserved all nine lines of output. Two overflows and one division
  by zero reported the same errors as MIR.
- The date and time program used 4,009 boxes against 6,009 at 1,000
  iterations. Over 53 pairs at the suite size, the median paired
  time ratio was 0.850 with a bootstrap interval of 0.829 to 0.900.
  CPU time was 0.877 and peak memory stayed at 12,416 KiB.
- All 163 focused compiler tests passed, including a repeat after
  changing the temporary counts to one pass per function.

## Short Dictionary Keys

An integer dictionary with up to eight keys of at most seven UTF-8
bytes keeps each whole key in a word. The high byte stores the length
plus one. Zero is an unused slot, so the empty key and keys ending in
zero bytes stay distinct. A 32-entry table suggests a slot. The lookup
compares the entire word, then scans all eight slots on a miss. Removal
closes the gap. Longer keys expand to ordinary entries. The ninth key
can still start a numbered sequence or a hash table.

- The initial layout test failed. The five focused tests and all
  2,032 runtime tests passed. Cases include colliding names in both
  layouts, overwrites, deletion, snapshots, insertion order, empty and
  multibyte keys, three layout transitions and 2,048 updates against
  an ordered reference.
- The interpreter spent 35% of its samples in the short-key read before
  this change and 29% afterwards. Over 55 pairs the median wall time
  ratio was 0.923 with a bootstrap interval of 0.907 to 0.935. The CPU
  time ratio was 0.910. The intervals for word frequency, SQL, the LRU
  cache and the document database all included one over 25 pairs each.
  These preliminary comparisons shared the machine with compiler tests.

## Returning Dictionary Values

The recursive lookup fixture exercises both signed limits. Using the
minimum integer to mean "retry the lookup" let a hit return one word
without a pointer. The two implementations agreed on the fixture.
The trial matched four more results and five errors, including missing
keys, bad indices and overflow. One of the fixture's four checks proved.
The recursive function accepts arbitrary keys, indices and operands, so
membership, bounds and addition remain runtime-checked.

I kept the fixture and dropped the calling convention change. Median
paired time ratios for the interpreter were 1.013 over 57 pairs and
0.981 over 75 pairs. Both intervals included one. I also dropped two
attempts to inline the regex state transition and a word-sized ASCII
decoder. Inlining the full transition grew the caller from 26,723 to
207,336 bytes. The smaller version gave inconclusive times. The decoder
passed 14 tests but took 1.034 times the previous SQL time over 67 pairs.

## Out-Of-Order Numbered Keys

After 1,024 inserts with no gaps in insertion positions, a text counter
table checks for a common prefix followed by canonical decimal digits.
If all suffixes are below 32 times the entry count, they can index a
table of positions. Zero marks a missing key. A second array records
insertion order and values. Deletions leave holes, which the runtime
compacts when they take more space than the live entries plus 64 slots.
A key or position outside the 16-bit range restores the hash table.
The dense consecutive representation still gets the first opportunity
to store an ordered sequence.

- The new tests first failed on the missing representation. The churn
  test originally expected an empty dictionary to have selected its
  representation before the first insert. The test checks that transition
  explicitly. All 73 collection tests and 2,036 runtime tests passed.
- Coverage includes a 19,000-operation ordered reference, snapshots,
  multibyte and empty prefixes, suffix 65,535, insertion 65,536,
  spelling changes, leading zeros and both integer limits.
- In 103 alternating pairs with identical compiled objects, the cache
  took 0.822 times the previous wall time and 0.782 times the CPU time.
  The bootstrap intervals were 0.693 to 0.940 and 0.749 to 0.804.
  Both intervals included one for word frequency, the ledger, SQL and
  the document database over 19 pairs each. Compiler tests shared the
  machine. The final comparison uses a separate run.

## Appending Fields And Joining Text

A list can append the bytes of a string field directly when a temporary
clone goes straight to that append. A list walk can release the row
between the two instructions. In that case the compiler holds the row
through the copy. An indirect field read can produce an owned string.
The append releases that copy afterwards. Intervening work or a read
of the clone prevents fusion. A format string with three or more
eligible text values can share one builder with its literals.

- The initial objects had no direct field append or combined text call.
  The first implementation also failed on a field kept inside a list.
  Reusing the existing borrowed field read fixed that failure.
  All 166 focused tests passed. Both fixtures proved every check, two
  for the append and five for formatting. MIR and both native modes
  matched. Additional runs checked 25 lifetime results and 800 formats
  with empty, multi-byte and zero-containing strings up to 2,048 bytes.
- Sorting 1,000 records allocated and freed 1,017 boxes against 2,017.
  With the same runtime and the usual suite input, 71 pairs gave median
  wall and CPU time ratios of 0.953 and 0.957. Bootstrap intervals were
  0.902 to 0.996 and 0.939 to 0.991. Compiler tests shared the machine.

## Scalar Helpers In Generators

A direct scalar reduction can call an ordinary function in the same
module. The function must have a single scalar return expression over
its scalar parameters. Both the body and contracts exclude calls and
reads of other state. Positional, shared parameters keep the original
calling convention. Captured callables, effects, defaults, generics,
decorators and mutable arguments keep the iterator adapters.

The reduction still calls the helper. A unary integer helper applied
to the range index can supply a polynomial upper bound from its body.
The verifier checks the precondition at the call and checks the
resulting prefix invariant. A postcondition alone cannot supply this
bound. The same calculation handles the direct arithmetic expression.

- Initially the adapter collected the result and strict verification
  failed on the helper precondition and the sum. With direct calls,
  all 16 fixture checks proved. Fourteen focused tests passed, including
  negative tests for a stronger precondition, an incorrect return and
  an incorrect bound. All 11 example checks proved. The example printed
  120 on MIR and native. The ten book checks passed.
- Additional programs matched 69 results across fallback calls,
  bounded sums, nested arithmetic, filters and short-circuiting.
  Four error cases retained the code, message and location, including
  an earlier prefix overflow followed by a later failing product.
- With 200,000 inputs the generator with helpers allocated and freed
  three boxes against 3,666,680. The old example required verification
  to be disabled to run. The new version proved all 15 checks.
  Over seven runs the medians were 2.82 and 858.54 ms respectively.
  On 64 changing limits near one million, the generator took 0.909
  times the corresponding loop over 17 rotations. Compiler tests
  shared the machine. Both Rust profiles agreed on seven input sizes.

## Sums Over Proved Ranges

A standalone native build can sum a polynomial of degree at most three
over `range(n)` with a fixed number of operations. The pass reads MIR
after verification. It accepts one addition to a private int64 total.
An optional remainder test selects or excludes one arithmetic progression.
A remaining trap, call, observable temporary, second update or scheduler
poll requirement keeps the loop.

The formula works modulo 2 to the power of 64. It divides the even
factor and the multiple of three before multiplying. The verifier
already checked that every executed product and sum in the source fits.
The formula itself can have larger intermediate values. For example,
the cube of the stride in the fixture exceeds 64 bits.

- The initial test had no range plan. LLVM kept the filtered loops
  with a dynamic endpoint. The new fixture proved 42 checks and matched
  MIR and both native modes. Four dynamic programs matched 18 endpoints
  apiece. LLVM kept all four loops with `--keep-proved-checks` and
  removed all four with proved checks removed.
- Twelve more sums proved 88 checks and matched 1,002 reference answers
  at 91 endpoints in both native modes. Python computed the sums term
  by term with unbounded integers. Nine smaller inputs also matched MIR.
- On 64 different endpoints near one million, filtering out multiples
  of three and summing the squares took 2.97 ms as a generator and
  2.92 ms as a loop over 49 rotations. The iterator in checked Rust
  took 71.64 ms and release Rust took 76.62 ms. In a separate 19-run
  comparison, a hand-written formula in Rust took 2.19 and 2.37 ms
  against 2.77 ms for the Aura generator. Timings include startup
  and shared the machine with compiler tests. These are small separate
  programs outside the 34-program comparison.
- All 30 focused compiler tests, ten book checks and library Clippy
  checks with warnings denied passed.

## Sums Through Helpers

A direct call on the range index can provide the filter or a term of
the sum. The compiler follows the helper's scalar instructions. Every
path it follows must return the same expression without an effect.
For a comparison such as `x < 100` it can take the true arm if the
range ends at or before 100. If any such bound fails, the formula
covers zero terms and the original loop starts at zero. This matters
when the last index lies outside a helper's precondition but the
filter would skip that call.

- The first regression test found no plan for a sum with two helpers.
  Nine focused tests passed after the change. A missing proof or
  a poll in either helper disqualifies that shortcut.
- Three programs proved 21 checks each. Both native modes matched a
  hand-written Rust formula at nine sizes for each program. One
  requires the loop for an endpoint of one million because the
  filter skips 999,999. Twelve more sums through helpers proved
  160 checks and matched the same 1,002 independent answers.
- Over 35 rotations with endpoints near one million, the generator
  using helpers took 2.84 ms against 116.19 ms before the change.
  The case that needs the loop for one endpoint took 4.38 ms.
  A hand-written formula in release Rust took 2.10 ms. In a separate
  67 rotations the generator took 2.75 ms against 2.72 ms for the
  corresponding loop. These times include startup and the machine
  was also building the compiler.

## Moving A Text Into A Box

A prototype passed a text directly to the box constructor instead
of passing a full runtime value. It passed 28 focused tests.
None of six programs had a conclusive change in 39 pairs. In 61 more
pairs the CPU ratios were 0.992 for word frequency, 1.002 for sorting
records and 0.998 for CSV aggregation. Dropped the change.

## Small Counter Slots

Eight short keys and their counts use eight preferred slots. Insertion
order takes a separate byte per entry. A miss checks the whole array,
including after deleting a colliding entry. Short inline text keeps
zeros past its length in the first word. Clearing a text resets those
bytes. Reads can then use the whole word without masking it first.

Both new tests failed before the change. One checked the 144-byte
size and a group of eight collisions. The other found leftover bytes
after clearing a text. All 94 focused tests passed after the change.
The previous layout occupied 168 bytes on this host. Clippy passed
on both libraries with warnings denied.

In 49 pairs the interpreter won 30. Cache simulation and word frequency
were close to parity. In a second comparison the interpreter won 67 of
99 pairs. The median paired ratio was 0.968 for wall time and 0.965
for CPU time. The wall time interval was 0.956 to 0.988. Peak resident
memory stayed at 12,416 KiB. Sampling attributed 25% to the inline
lookup and 0.5% to collision scans.

## Short Concatenation Chains

The runtime validates each input string and sums its length.
If the full chain fits in the 29 bytes of inline text storage,
it copies each part directly into that storage. This saves a
separate string buffer. Larger chains retain their size checks
and report the first concatenation beyond the limit.

The initial test found separate storage even at length zero.
All 33 focused tests passed with the inline path, including every
length from zero through 30, a four-byte character, empty parts,
an invalid UTF-8 boundary and the existing size error.

A separate instrumented run counted 458,333 concatenations and
5,075,071 bytes in word frequency. All of those results fit inline.
The change saves one backing allocation per result. The caller
still allocates a box. In 69 pairs wall time was 0.978 times the
previous implementation. The interval ran from 0.950 to 1.005,
so this run does not establish a speedup. Record sorting used no
such calls and measured 0.994. All 171 focused compiler tests passed.

## Lookup And Dispatch Experiments

A dictionary probe tried a separate fast return for a hit in the
preferred slot. The interpreter hit all 9,705,140 inline probes in
an instrumented run. In 79 pairs the separate return won 38 times.
Its median ratio was 1.009 with a wall time interval from 0.989 to
1.026. CPU time gave 1.010. The branch keeps the combined probe.

Varying LLVM's threshold for copying a short tail of instructions
did not duplicate the interpreter's jump table. In 29 rotations
the bytecode program took 47.99 ms with the usual settings and
46.60 to 48.69 ms with the alternatives. No flags changed.

The full compiler library build that includes the modular prefix
work passed all 3,432 tests. It predates the changes to generator
helpers, polynomial sums and counter calls.

## Whole Suite After Numeric And Dictionary Changes

At `bb785c13`, all four builds agreed on the check output and
the timed output of all 34 programs. The order rotated for 11
measurements. The 28 single-threaded programs ran on CPU 2,
with the other six free to use every CPU. A compiler build ran
on other CPUs during part of this comparison.

| Programs | Checked Rust | Release Rust | 0.19 cutoff |
| --- | ---: | ---: | ---: |
| All 34 | 0.927 | 0.971 | 0.772 |
| Excluding five loopback cases | 0.933 | 0.934 | 0.712 |
| Excluding task pool as well | 0.943 | 0.971 | 0.700 |

Aura won 18 against checked Rust and 17 against release Rust.
The browser had the highest ratios, 1.815 and 1.761. SQL was
at 1.710 and 1.675. Word frequency was at 1.157 and 1.181.

The result varies with conditions. Resampling whole rotations
within each of the same 34 programs 3,000 times gave central
95% intervals of 0.861 to 1.008 for checked Rust and 0.870 to
1.021 for release Rust. This measures the sensitivity of this
fixed suite to the timings. It does not measure how representative
the programs are. The corresponding interval against the 0.19
cutoff was 0.695 to 0.821. This run misses the 18-win target
against release Rust. It cannot establish a general lead over Rust.

## Temporary Counter Keys

A helper can take a string key by value, update a counter on a
hit and insert the same increment on a miss. The compiler checks
that both arms dispose of the key and do nothing else. If a
direct call consumes a fresh clone of a separate local, the
caller lends the local's bytes. If it consumes a concatenation,
the caller provides 64 bytes in its frame. Longer results transfer
an ordinary box to the helper. All paths check UTF-8, the total
length and the original arithmetic.

The first object test failed on a clone. A separate check found
a two-part sum still calling the boxed helper. The runtime test
failed until the new call was available. It checks lengths zero
through 96, guard bytes, invalid UTF-8 and a separate box above
the limit. Merely changing the caller was insufficient. In two
and 200 iterations combining a clone and a three-part sum, boxes
rose from 7 to 205 on the previous build and from 7 to 403 on the
first attempt. The entry loan was materializing both keys after
the probe. Only a probe that needs the ordinary walk requires
a box there.

With the correction, the two calls together use five setup boxes
and free all five after 200 iterations. The allocation regression
also includes a two-part key and checks constant counts for all
three forms. Three fixtures agree under MIR and both native check
modes. The new fixture proves one of two checks. The verifier does
not model the previous value of a dictionary counter, so its
addition remains runtime-checked. Another test ran 218 calls with
short, empty, Unicode, long and repeated keys, preserving the
dictionary's iteration order and a snapshot in both native modes.
The interpreter and an independent reference gave the same results.

On the word frequency input of 500,000 words the number of boxes
fell from 2,084,691 to 1,126,358, and clones from 1,000,001 to
500,001. Both runs freed every box. The new build won 50 of 67
pairs, with median wall and CPU time ratios of 0.885. The wall
time interval was 0.861 to 0.916. In 29 rotations on CPU 4 the
program took 284.09 ms against 314.03 ms before, 261.45 ms for
checked Rust and 266.75 ms for release Rust.

Six overflow cases covering both kinds of key, Unicode, empty text
and a 98-byte local preserved AU4002, the value 9,223,372,036,854,775,809,
line 4 column 13 and the helper's name in both native modes and MIR.

## Integer Methods Between String Parts

An interpolation can borrow a list element across a call to a
method that reads and writes only its own integer fields. The method
takes no arguments, has one block and uses only integer calculations.
The call stays at the original instruction. The string length check
still precedes any arithmetic diagnostic.

The new test found zero of two eligible parts before the change.
All 173 focused compiler tests passed, including the cases that add
a print or branch to the method. The full runtime suite passed
all 2,040 tests. Both native modes and MIR matched an independent
reference on 35 pairs of empty, Unicode, short and long strings
and the final state of the receiver. An oversized addition reported
AU4002 at line 6, column 29 in all three modes. The test helper
has no length precondition, so its two arbitrary list indices still
require bounds checks.

On 1,000 lines the regex scanner allocated and freed 10,033 boxes,
down from 13,033. Over 57 pairs on CPU 4 the median time fell from
379.46 to 352.42 ms. The paired wall time ratio was 0.928 with an
interval of 0.883 to 0.956. Both programs used 12,416 KiB.

Moving a common guard outside two adjacent branches and combining
two stores with a select gave a record sort ratio of 1.005 in 99
pairs. No branch rewrite was retained.

## Word Copies With Optional Edits

A cloned word can keep the bytes of an element in a private list.
Every path must leave the source alone until the local releases
the bytes or appends them to a separate list. Changing case or
adding a literal produces a new text owner at that operation. A
parameter must be borrowed immutably. The compiler checks the
source and destination of each operation.

The new object test first found neither view operation. It accepts
the two case and suffix paths and rejects a growing list, a store,
a print, another assignment and a conditional clear. The box test
first counted 403 versus seven boxes for 400 versus four words.
Both sizes use the same number of boxes after the change. The
destination still copies one text per element, so the test counts
one logical copy per element.

- The focused compiler suite passed 174 tests. The new fixture
  proved ten of ten checks. It and three other fixtures matched
  expected output in MIR and both native modes.
- Twenty calls selecting 2,290 words agreed with an independent
  reference in all three modes. They included Unicode case
  expansions, empty and long strings, source growth, replacement
  and repeated clears. The native programs freed all 2,691 boxes.
- Word frequency used 778,415 boxes against 1,126,358. Both builds
  freed them all. The wall time ratio was 0.978 over 61 pairs and
  0.990 over a further 127. Both intervals included parity. This
  is an allocation reduction with inconclusive timing.

## String Indices In Immediate Copies

A read of `table[key].clone()` from a string dictionary can use a
parameter or a borrowed list element directly. The runtime copies
the result under the dictionary borrow. On a miss it reports the
same key and span after dropping that borrow.

- The compiler test first found a key box. The runtime test first
  lacked the entry point. The ABI order assertion caught a misplaced
  expectation. Both targeted runtime tests and all 176 focused
  compiler tests passed after the change.
- Both native modes agreed with MIR on 234 lookups and five misses.
  The cases included empty, long, quoted and non-ASCII keys.
- Rendering 100 pages used 27,550 boxes against 29,950. Both
  programs freed all of them. Clones fell from 12,709 to 10,309.
  The wall time ratio over 59 pairs was 0.986. Its interval of
  0.955 to 1.005 includes parity.

## Bounded Sparse Integer Pairs

A sparse dictionary of two int64s tries a compact index after
256 insertions. One 64-bit word holds the key plus one, its insertion
position and the value. Each lookup examines at most 16 consecutive
buckets. A deletion, a key outside 0 through 2,147,483,646, a value
outside the signed 16-bit range, a full probe or an insertion past
8,192 entries rebuilds the keyed index from the ordered slots.
Consecutive keys still need no index. Snapshots retain their own slots.

- The first two tests lacked the packed representation. They check
  copies, overwrites, clears, cluster exhaustion, wide writes, growth
  and reinsertion. Existing hint tests exercise the keyed fallback.
- The two native modes agreed with a separate dictionary model on
  3,910,960 lookups each over 70 input shapes. MIR matched three
  smaller cases. In this probe 24 of 33 checks were proved. The
  command line indices and unbounded arithmetic stayed runtime-checked.
- LZW compression took 0.885 times its previous wall time and 0.892
  times its CPU time over 93 pairs. The wall time interval ran from
  0.860 to 0.933. Median peak memory was unchanged.
- All 101 focused tests passed after tightening the limits and
  keeping the wide-pair hint tests on the general representation.
  This run also included replacement and JSON layout tests.

## Full Comparison With Packed Pairs

The compiler at `eedca7a2` used the new index before the last
store refactor. The pilot rotated this build, the 0.19 cutoff and
both Rust executables over 11 repetitions. It pinned 28 programs
to CPU 4. All 34 results matched on the check and timed inputs.

| Programs | Checked Rust | Release Rust | 0.19 cutoff |
| --- | ---: | ---: | ---: |
| All 34 | 0.895 | 0.883 | 0.740 |
| Without five loopback programs | 0.837 | 0.857 | 0.692 |

The branch was faster on 23 programs against each Rust profile
and 31 against the cutoff. Within-program resampling gave intervals
of 0.834 to 0.947 and 0.848 to 0.961 for the two Rust ratios.
These intervals describe one run on a shared machine. They exclude
differences between runs. SQL exceeded the target with ratios of
2.051 and 2.132. The scheduler-sensitive results varied again.

## Short Replacement Results

The length pass of a literal replacement chain knows whether the result
fits inside a text value. It can start with an empty inline text for a
result of at most 29 bytes. Larger results reserve their computed length
before copying. No-match replacements keep the existing text.

The regression first found a separate six-byte buffer. The test varies
the prefix, UTF-8 replacements and result length across the inline limit.
All 12 text method tests passed. With 51 pairs each, the template and
Markdown wall ratios were 0.985 and 1.028. Both intervals included one.
This saves a backing allocation for short changed results. The runtime
comparison also included JSON metadata and the final integer pair store.

## Read-Only JSON Traversal

A parsed document stores 16-byte nodes in preorder. Each object stores a
key before its value. One padding byte distinguishes keys. The box view
names the exact span of the subtree so a walk starting at a child stays
inside that child.

A function can accumulate int64 fields in one pass if it matches every
variant, applies only local scalar updates and recursively visits each
child once in order. Object lookups must use the key of that very
iteration. The compiler checks the loop edges, releases and writeback.
It keeps the original calls for other layouts, task safepoints, debug
builds, freestanding code and callers with write-through arguments.

The loop reads the decoded byte lengths and numeric payloads. The
integer operations remain checked. Until success every change is private.
An overflow or a possible rounding error takes the original function
with the original arguments. This preserves partial updates, diagnostics
and the recursive call chain.

- The allocation test first counted 1,100 boxes on 120 objects and
  24 on two. Both sizes now use the same number. The initial tests
  lacked the key marker and compiler plan. Nine changes to the visit
  independently prevent the plan.
- All 101 focused runtime tests and 179 focused compiler tests passed.
  All nine CLI backtrace tests passed, including replay after partial
  updates, integer overflow and an out-of-range round. MIR and native
  diagnostics agreed on the message, location and six call frames.
- Four fixtures passed in MIR and both native modes. The recursive
  fixture proves one of eight checks. Six unbounded arithmetic checks
  and one check depending on the unmodeled byte length remain
  runtime-checked. Both native modes agreed with an independent traversal
  on 516 documents and trapped on six out-of-range inputs. MIR also
  checked 14 documents and the six failures. Integral decimal JSON
  numbers count as integers in the reference.
- Two JSON rounds used 15,529 boxes against 68,457. All were freed.
  In 71 pairs with the same runtime, the wall time ratio was 0.351
  with interval 0.334 to 0.359. In 25 rotations the benchmark took
  45.67 ms against 135.44 before the change, 121.08 for checked Rust
  and 117.61 for release Rust.
- Clippy passed with warnings denied on both libraries.

## Decode Directly Into A String List

For an immediate append, a byte decoder can pass its slice and
a literal error result to the list. This removes the separate UTF-8
check before the copy. An invalid slice of bytes supplies the same
literal as the decoder. Any computation or effect in that arm keeps
the original call. Negative endpoints, unavailable storage and range
errors also run the original decoder. A join and a named local still
require a validated text view.

- The runtime operation was missing and the compiler test could not
  find its call. Five focused runtime tests and 180 compiler tests
  passed. The compiler rejects an effect or a formatted error result.
  Raw bytes can reach only the matching append in the same block.
- Four fixtures matched in MIR and both native modes. The new list
  fixture proves three of four checks, including the result length.
  The slice stays runtime-checked because it accepts arbitrary signed
  endpoints. All three backends matched an independent check on
  4,282 slices and seven range failures.
- SQL made 213,398 combined calls in place of 426,796 separate calls.
  Over 79 pairs the wall time ratio was 1.002, with interval 0.967
  to 1.019. The browser did not use this path. In 25 rotations,
  SQL took 73.79 ms against 41.61 for checked Rust and 42.01 for
  release Rust. The browser took 248.92, 135.10 and 138.84 ms.
- A focused test compared a literal fallback with a conditional
  fallback, which keeps validation separate. Each run appended
  100,000 tokens. Over 39 pairs the median time ratio was 0.985
  for a six-byte token and 0.542 for 513 characters of mixed UTF-8.
  This test measures repeated decoding, not the SQL workload.
- All 2,047 runtime library tests passed. The 180 compiler tests
  passed again after sharing the decoder analysis across callers.
  A separate experiment returned a frozen string payload directly
  in generated code. Over 115 SQL pairs its median ratio was 0.996
  with interval 0.980 to 1.020. I kept the existing runtime check.

## Full Comparison After JSON And Decode Changes

At `34d1e21b` the 34 programs passed both input checks in all
four builds. The pilot rotated the executables over 11 repetitions,
pinning 28 programs to CPU 4 and leaving six scheduler-sensitive
programs free to use the machine. Other builds shared the host.

| Comparison | Median | Wins | Median without five loopback programs | Wins without loopback |
| --- | ---: | ---: | ---: | ---: |
| Checked Rust | 0.824 | 25/34 | 0.816 | 21/29 |
| Release Rust | 0.831 | 24/34 | 0.817 | 20/29 |
| 0.19 cutoff | 0.759 | 29/34 | 0.695 | 26/29 |

The cutoff took 1.161 times checked Rust and 1.253 times release
Rust at the median. The largest ratios on the branch were 1.928
and 1.899 for the browser. SQL took 1.543 and 1.702. JSON took
0.389 and 0.409. The task pool took 1.114 times the cutoff.

Within-program resampling gave median intervals of 0.798 to 0.889
and 0.806 to 0.896 for the two Rust profiles. The corresponding
interval for the largest release ratio reached 2.260. The point
estimates meet the targets on this run. The slowest comparisons
remain sensitive to the scheduler and the host load.

## Counting Regex Replacement Characters

When the only use of a regex replacement is its length, the native
backend counts Unicode scalars during expansion. The original string
builder and the counter share the same group expansion and byte limit.
On a failed expansion or an active builtin budget, the original method
runs at the call site. Its diagnostic includes the method's frame.
A named result with any other use still holds a string.

- The new fixture initially called the string-producing operation
  three times. The runtime counter did not exist. The representation
  test counted 107 boxes for 100 calls and 17 for ten.
- All 21 regex runtime tests passed, including an exact 64 MiB result
  and a final byte that exceeds the limit. The compiler initially
  missed a release after the call. It now emits that release at the
  join. The new test, the split regression and the runtime operation
  coverage check all passed.
- The replacement and split fixtures passed in MIR and both native
  modes. The two replacement length contracts proved. Adding a length
  to an arbitrary total stays runtime-checked for overflow. Each
  native mode matched the interpreter on 3,264 length checks across
  captures, empty matches, Unicode and group references.
- The representation test reports constant box counts with all
  boxes freed. An over-limit expansion produced AU4005 with the same
  message and three frames in MIR and direct execution.
- The scan used 200,000 direct counts. With the same runtime, 47
  alternating pairs gave a wall time ratio of 0.948 and interval
  0.913 to 0.964. In 21 rotations the scan took 303.01 ms against
  326.93 before the change, 288.63 for checked Rust and 276.92 for
  release Rust.

## Lists Of Matched And Split Text

A regex search that returns strings keeps the text payloads together.
This includes the list of captures, its participation flags, matches
from `find_all` and fields from `split`. Native string splits can use
the same storage. Each entry occupies 32 bytes on this x86-64 host.
A general value occupies 64. A copy shares its buffer until a write.
A mixed edit restores whole values. A loan that needs separate boxes
uses the existing read threshold before converting the whole list.

The native view exposes only the length until repeated string reads
pay for a table of byte addresses. A write that detaches the buffer
invalidates the old table. Taking a length reads the string in place.
Whole-value access, sorting, slicing, joining and iterator traversal
also accept the packed form.

- The first tests had no text storage to call. Further tests exposed
  a missing join case, a conversion through the scalar API, a missed
  view promotion and a first read that boxed every item.
- A separate test on this branch passed one word of output storage
  to `aura_direct_vec_str_element_words`, which writes two. The test
  reserves both words and checks the size and owner. Generated code
  already reserves 16 bytes for this call.
- All 2,056 runtime tests passed. Both libraries passed Clippy with
  warnings denied. All ten backtrace tests passed against the installed
  compiler. An earlier run during the runtime build returned AU2002
  instead of the expected application diagnostics in three cases.
- The new fixture proved all ten checks and ran under MIR and both
  native modes. Each native mode matched the original interpreter
  byte for byte on 1,350 lists, including split results, edits to a
  copy, Unicode, repeated reads and stable sorting. The replacement
  tests still matched 3,264 lengths and the AU4005 diagnostic.
- In a process that keeps the 500,000 results of `find_all` for a
  single letter, median peak resident memory fell from 35,252 to
  19,576 KiB over 23 rotations. The program prints the count and
  the first and last results. Its median wall time fell from 70.64
  to 56.75 ms on a loaded host.
- The full scan and match programs took 0.988 and 1.028 times their
  previous wall times in 47 pairs. Both intervals included one.
  The memory result applies to large retained lists. Neither program
  showed a reliable wall time improvement. Ten programs matched the
  previous build and both Rust profiles over 17 rotations.

## Formatting Into An Addition

When a string addition consumes a private formatted suffix, the
compiler formats the evaluated parts into scratch space. It keeps the
left operand alive until the addition finishes. Another use of the
suffix, an unexpected release or a borrowed result keeps the ordinary
calls. The runtime checks the formatted length before the combined
length, so an error still points to the operation that failed.

- The first tests found the extra addition call and the extra boxes.
  Seven compiler tests, the runtime cases and the representation
  test passed. The fixture proved all ten checks. Both native modes
  matched MIR on 4,320 cases. Both AU4005 failures matched the
  original diagnostics and frames.
- For 100,000 rows the program allocated 200,003 boxes instead of
  300,003 and freed all of them. At 350,000 rows, median paired wall
  time was 0.876 of the previous build over 61 pairs. The new build
  won 53 pairs. The full regex scan measured 1.003 with an interval
  from 0.980 to 1.049. It showed no reliable improvement.
- The interpreter with packed split and match results also matched
  the original interpreter on the 1,350 lists above.

## Typed String Lists

A typed empty string list starts in packed storage. Literal, copied and
moved strings append directly to that storage. Line splitting,
whitespace splitting and program arguments also return packed lists.
A spare string list keeps only a packed buffer. Reusing a generic
buffer would change the representation of the next fresh list.

- The first tests expected packed strings and found whole values.
  A separate test borrowed bytes from a temporary copy, which died
  before the call. Two tests now borrow the bytes from the actual
  list element, matching generated code.
- All 2,061 runtime tests passed. Before the final buffer correction,
  both native modes and the updated interpreter matched the original
  interpreter on 162 cases and 2,193,598 output bytes. The cases cover
  copies, shared storage, appends from a prior read, sorting, slicing,
  clearing, joining and Unicode. The checker rejects an overlapping
  read and append in one call with AU3002.
- The first append measurement took 1.106 times the previous wall
  time. A trace showed that the spare from program arguments grew to
  32 MiB for 500,000 words. Two tests reproduced the unexpected
  representation, one through the host function and one with an
  explicitly generic spare.
- After the correction, the same trace grew to 16 MiB. Both native
  modes still matched all 162 cases. With 39 pairs on CPU 4, each
  program retained 500,000 strings and printed the count and the
  first and last strings after reversing the list.

| Source | Old peak KiB | New peak KiB | Paired CPU ratio | Paired wall ratio |
| --- | ---: | ---: | ---: | ---: |
| Append short strings | 33,616 | 18,000 | 0.749 | 0.725 |
| Whitespace split | 35,780 | 20,180 | 0.776 | 0.662 |
| Lines | 43,344 | 27,704 | 0.697 | 0.615 |

The host was busy. The whitespace wall interval included one. The
peak memory was lower in every pair for all three workloads. In 57
pairs each the browser, SQL, word frequency and spreadsheet measured
1.023, 1.020, 1.061 and 1.000 times the previous wall times. Every
interval included one. The improvement is clearest when a program
keeps a large number of short strings.

## Escaping Into A Join

A private string buffer can append the output of a helper that only
replaces literal ASCII bytes in a borrowed string. The compiler checks
the helper body, the use of the result and the buffer's uses through
calls. Unchanged input stays borrowed. Ordinary lists, active builtin
limits and oversized replacements take the original call path. Debug
and safepoint builds keep the call.

- The first tests found a separate call and 105 boxes on a small input.
  The revised program uses 15. Seven compiler and 21 runtime tests
  passed. The fixture and two related fixtures matched in MIR and
  both native modes. The CLI allocation test passed.
- Both native modes matched MIR on 3,200 combinations and 1,219,433
  output bytes. A 14 million byte input that failed during escaping and
  a seven million byte input that failed at the final join retained
  AU4005, the source positions and each original call frame.
- The verifier does not model the length of the final join. It reported
  AU5104 for a positive length postcondition. The run fixture checks the
  actual empty and Unicode outputs and makes no claim about a proof.
- A short repeated escape went from 850,007 boxes to seven. In 63
  alternating pairs the median wall time ratio was 0.820. The template
  benchmark on 10,000 pages went from 2,750,050 boxes to 1,920,050.
  All were freed. The byte count of 24,538,410 and checksum of
  497,128,416 matched. The paired wall time ratio was 0.886, with
  a bootstrap interval of 0.860 to 0.905.

## Reading Compact Numbered Keys

After promotion to a dense index, a dictionary can check the prefix
and at most five decimal digits directly. A leading zero is allowed
only on the number zero. Each byte must be an ASCII digit. Conversion
to a slot still checks the 16-bit limit.

The first test lacked the decimal reader. It now checks every slot,
all other byte values in each digit position and several prefixes.
The focused runtime suite passed. On the least recently used cache
benchmark, 107 alternating pairs took 0.964 times the old CPU time.
The bootstrap interval was 0.946 to 0.992. The wall time ratio was
1.010 with a wide interval of 0.735 to 1.215. Neither time measure
showed a clear change on the ledger, interpreter or word counter.

## Literal Prefixes And Suffixes

For a prefix or suffix of up to 16 bytes, little-endian native builds
compare the literal bytes in place. A length check precedes both the
suffix offset and the loads. An empty literal always matches. A longer
literal, substring search or strip operation keeps its runtime call.

- The first object test found both affix calls. Testing the longer
  literal needed a separate borrowed parameter and boxed trim result.
  All ten focused compiler tests passed. The three fixture contracts
  proved and the CLI passed all 38 representation tests.
- Both native modes and MIR matched 23,976 prefix and suffix results
  from an independent implementation. These cover raw and trimmed
  text, zero bytes, Unicode and lengths on both sides of the limit.
- In 51 pairs, checking 3.5 million paths won every pair. The paired
  median wall time ratio was 0.740 with a bootstrap interval from
  0.691 to 0.775. Word frequency measured 0.901 in the same build.
  The intervals for the browser and regex scanning included one.
  Other dictionary experiments were in this build and the machine
  was sharing CPU with the compiler tests.

## Replacing Text In A Private List

A write from borrowed bytes copies the source before releasing the old
text. If the list owns its storage, it updates the slot directly, clears
the cached type and refreshes that entry of any string view. Snapshots,
shared lists, out-of-range indices and incompatible storage keep the
usual write and diagnostics.

- The first regression lacked the private write. A second assertion
  caught a stale shape tag. Both pass for packed and ordinary lists,
  including negative indices, snapshots, Unicode and a zero byte.
- Across 65 pairs, replacing 1.6 million strings in 4,096 slots took
  0.621 times the previous wall time. The bootstrap interval was 0.584
  to 0.638. The trial also included a case conversion experiment that
  this program does not use. The write helper's length contract proved.
  Two reads after a built-in loop kept runtime bounds checks with AU5104.

## Experiments Left Out

- Converting inline ASCII case in overlapping 16-byte blocks took
  1.148 times the previous wall time on short ASCII words in 45 pairs.
  The interval included one on a mixed Unicode input. The verifier
  left one addition runtime-checked because it does not model the
  length after case conversion.
- Returning a pointer for recursive dictionary hits and trying a
  separate mutable lookup gave no repeatable gain. Over 79 pairs the
  pointer version measured 0.985 times the previous wall time, with
  an interval from 0.930 to 1.020. The existing calling convention stays.
- Inserting prefetches ahead of a walk down a binary heap improved
  one graph run. All three follow-up variants had intervals including
  one in 45 rotations. Forwarding unchanged return fields through LLVM
  calls also gave mixed results on regular expression matching.

## Small Class Instances

A typed class instance keeps up to five words of fields inside the
runtime value when eight-byte alignment suffices. Larger blocks and
those requiring stricter alignment keep their allocation. Copies move
the bytes and retain their field boxes. Each new box takes its field
address after the final move. On this 64-bit host a value still takes
64 bytes and its box takes 144.

- The initial regression found a separate allocation for five words.
  It checks the address in both construction paths, clones and moves,
  the sixth word and text that outlives the original instance.
  All 23 focused tests passed. The runtime suites passed 2,069 tests
  before the tag fix and 2,068 after it and the ASCII experiment's
  removal. They included the experimental dictionary calls.
- Nine fixtures matched their expected output under MIR and both
  native check modes. They exercise field loans, tasks, drop hooks,
  list copies, strings and swaps.
- In 55 pairs creating and reading 120,000 records, the median
  wall time ratio was 0.936 with a bootstrap interval from 0.908
  to 0.984. Median peak memory went from 77,820 to 72,188 KiB.
  All six checks on this probe proved. The browser, SQL, order book
  and spreadsheet wall time intervals included one. The spreadsheet
  CPU time ratio was 1.051 with an interval from 1.029 to 1.072.
- Both native modes matched the 11,248,563 output bytes from MIR on
  918 cases with two through nine fields, list growth, copies,
  reversal and nested writes. The verifier did not prove that a
  copied list keeps its length through every field write in a loop.
  The 18 affected bounds checks stayed in the first program. With
  explicit index guards, all 54 checks proved. The verifier also
  reported six unused preconditions limiting the test sizes.

The guarded version also produced the same 11,248,563 bytes in MIR
and both native modes. The field union uses the C layout so its inline
array starts at the address that generated code reads. The 3,447
compiler library tests through the regex length change passed.

## Growing Large Text Counters

The hashed form of a string counter dictionary starts with one table.
After the sample for numbered keys it can split a full table into 32
parts. A later resize only holds the old and new storage for one part
at once. Each part uses the same hash, exact key comparisons and global
insertion positions. Removal still compacts positions across the whole
dictionary when there are too many gaps.

- The first test could not find the parts. All 15 focused tests passed.
  The new cases build 12,000 counters both by insertion and through
  mutable loans. They remove 10,000 entries, check a snapshot and
  verify the order and values of 7,000 remaining and reinserted keys.
- A replay of all 958,333 updates in word frequency used the same
  counts and positions with nine storage policies. The 32-part replay
  took 0.822 times the baseline in 33 rotations. This isolates the
  table and excludes the rest of the program.
- The full program at 500,000 words used less peak memory in all 69
  pairs. Median peak resident memory went from 22,724 to 15,252 KiB.
  The wall time ratio was 0.972 with an interval from 0.937 to 1.004.
  SQL, ledger, cache and interpreter intervals included one as well.
  The whole-program evidence supports a memory saving at this size.

## Full Comparison After Class Storage

At `4666be60`, all four builds matched the check and timed outputs of
all 34 programs. The run rotated the four builds eleven times per
program. It pinned 28 programs to one CPU and let the scheduler choose
cores for the other six. Each row compares the median wall time per
program before taking the median across programs.

| Aura build | Rust profile | Median | Wins | Largest ratio |
| --- | --- | ---: | ---: | ---: |
| Cutoff | Checked | 1.085 | 12 | 3.304 |
| Branch | Checked | 0.832 | 23 | 1.761 |
| Cutoff | Release | 1.243 | 10 | 3.345 |
| Branch | Release | 0.849 | 24 | 1.783 |

The branch took a median 0.726 times the cutoff. Excluding the five
loopback programs gave 0.832 times checked Rust and 0.837 times release
Rust. Keep the scheduler caveat on individual networking results.
Resampling runs within each program gave median intervals of 0.803
to 0.902 and 0.811 to 0.895. SQL had the largest observed ratios.
The intervals for the largest ratio reached 2.215 and 2.263.

A follow-up compared the apparent slowdowns against the cutoff in
alternating pairs. The order book and bytecode interpreter took 0.994
and 0.993 times the cutoff across 77 pairs. Both intervals included
one. The document database took 1.052 times the cutoff over 43 pairs
with a wall time interval of 1.023 to 1.152. Its CPU time interval
included one.

## Larger Word Counts

The first size sweep showed a slowdown at 3.5 million words. A second
measurement rotated the two builds for 27 matched pairs per size.
Outputs matched at the check and timed sizes. At 1.5 million words
peak memory fell from 45,660 to 30,720 KiB. At 3.5 million it fell
from 49,360 to 45,084 KiB. Every pair used less memory at both sizes.
The ratios of wall time were 0.950 and 1.045. Both intervals included
one, as did the interval at 100,000 words. The memory gain varies with
the number of distinct keys and the point at which a table grows.

## Searching Byte Lists

A native loop that scans a list of bytes for an equal byte can compare
16 bytes per step. The compiler checks the length test, the read and
the whole path on a miss. Only the index may change there. It checks
the type of the direct list view before loading any bytes. The final
vector can overlap an earlier vector only where the earlier test found
no match. Each load lies within the list and the current scheduler
budget. The scalar loop still handles a match, negative indices, short
tails, other layouts and every yielding iteration.

- The first compiler test missed both operand orders. A helper call
  after the first scalar miss saved time on long runs and cost too
  much on short ones. Its inline replacement emits a vector comparison
  and counts the trailing zero bits of a mask with a sentinel. The new
  test failed against the helper build. All seven focused compiler and
  ABI tests passed with the inline comparison. The runtime ABI stays
  unchanged.
- The fixture proved all 20 checks. Both native modes and MIR matched
  an independent reference on 1,100 searches across all byte values,
  negative and oversized starts, multiple vector lengths and long runs.
  The test program proved 1,248 of 1,248 checks. A second program
  proved all 101 checks and made 96 searches with tasks enabled.
  Instrumenting the yield function across threads counted 170 calls
  in each native mode and the scalar control.
- With 200,000 separators per run, the inline loop took 0.834 times
  the earlier wall time at 10 bytes per gap, 0.610 at 20, 0.407 at
  64 and 0.156 at 500. It took 1.108 at zero and 1.051 at two.
  These measurements used 39 alternating pairs per gap up to 64
  and 21 pairs at 500. At 64 the build keeping proved checks took
  0.491 times the previous wall time over 31 pairs.

## Consecutive Integer Keys

An integer store after promotion checks whether the current keys and
the new key form a consecutive run. On a match, the offset from the
first key gives the slot. The dictionary keeps all keys and values in
insertion order. It can answer an integer lookup without allocating or
hashing, including one with a boxed key. A generic query can build the
hashes on demand. A gap, removal or other structural write through the
hash table returns to ordinary indexed storage.

- The first test could not find the implicit index. The boxed lookup
  test then caught a read that rebuilt the index. Tests cover 4,096
  keys at five starting points including both limits, overwrites, gaps,
  snapshots, mixed keys, deletion and reinsertion.
- The 80 collection tests passed. A runtime test that waits for a
  blocking worker failed when all threads shared a single CPU. It
  passed in isolation and all 2,068 runtime tests passed with normal
  scheduling. The timeout and the test are unchanged.
- A label dictionary with 150,000 keys and 1.8 million probes took
  0.893 times the previous wall time over 39 alternating pairs.
  The interval was 0.774 to 0.992. All 12 checks proved after guarding
  the command line index. This measurement predates the boxed lookup
  change. The document database took 1.014 times the previous wall
  time over 41 pairs with an interval of 0.883 to 1.106. The intervals
  also included one for the ledger, interpreter, cache, SQL engine,
  spreadsheet and graph traversal, each over 29 pairs.

## Counted And Sentinel Searches

The byte search also handles a unit-step range and a loop that advances
until it sees a delimiter. A range leaves its last binding to the scalar
loop. The vector reads stop before the end of the list even if the caller
passes a larger limit. For a missing delimiter the scalar loop still
makes the invalid read and reports the failing index.

- The code generation test first missed the counted loop. All eight
  focused compiler and ABI tests passed. They include variants that
  write to the list, change the step or depend on an earlier iteration.
- The range example proved all seven checks. In a matrix of 1,801 calls
  the verifier proved 3,809 of 3,813 checks. It reported AU5101 for the
  index and addition in both sentinel loops. Neither contract guarantees
  a delimiter. The two native modes and MIR matched an independent
  reference on every result. With a missing delimiter or an oversized
  range both native modes still reported AU4003 at index 8,193 for
  a list of length 8,193.
- With tasks active both native modes and the scalar control yielded
  253 times across 144 searches. This probe proved 248 of 250 checks.
  The same two sentinel checks stayed in the program.

## Zero-Filled Scalar Lists

A bulk fill of an empty scalar list can ask the allocator for zeroed
storage. The runtime does this only for a growth of at least 4,096
elements with an all-zero bit pattern. It checks the array layout first.
A failed request leaves the list available for the original loop.
A nonempty list, sufficient capacity or a negative floating-point zero
uses the existing fill.

- The regression test could not find the helper before implementation.
  Both fill tests passed. They cover all 11 supported element types,
  growth after a write, negative zero and layout overflow.
- A sparse probe allocated eight million integers, wrote the last one,
  then read the endpoints and length. All nine checks proved. Over 33
  pairs the median time ratio was 0.080, CPU time 0.068 and peak
  resident memory 0.194. This result depends on the allocator and how
  many pages the program touches. The image filter writes every pixel.
  Over 75 pairs its median was 0.994 with an interval of 0.955 to 1.020.
  Other work ran on this host during these measurements.
- A second version with an explicit length invariant proved all ten
  checks but still emitted individual pushes. The compiler needs to
  recognize the remaining calculations of a proved loop invariant.

## Sorting Compact Text Lists

Compact string lists try the single-word ordering described above.
The sorter reads the bytes from the stored strings. It can skip
building a separate list of references when the key and its original
position fit together. A direct sort applies the permutation to the
strings. A keyed sort returns the positions. Both preserve ties even
in reverse order. Long strings, ambiguous padding and keys that need
too many bits retain their comparison paths.

- The new test first failed on the missing generic operation. All 20
  list sort tests passed. The test compares both sort directions and
  permutations against a stable sort and checks a retained snapshot.
- Sorting 100,000 records took 0.894 times the prior wall time across
  81 alternating pairs. The interval was 0.871 to 0.933. CPU time was
  0.888 and peak memory was unchanged. Word frequency took 1.003 times
  its prior wall time over 27 pairs, with an interval of 0.963 to 1.051.
  Both builds in this comparison included the same experimental decimal
  reader. That reader passed the 14 text dictionary tests and was faster
  on isolated keys. Over 131 cache pairs wall time was 0.995 and CPU
  time was 1.019. I dropped it.
- The search changes emitted vector comparisons in the Markdown
  renderer, SQL engine and browser. Their wall time intervals included
  one over 53, 53 and 23 pairs. Another experiment split 102 cold
  regions into separate functions for pattern matching. Over 49 pairs
  CPU time was 0.992 and the wall time ratio was 1.066. Both intervals
  included one. The extra pass is out.

## Proved Length Invariants

An explicit length invariant binds the range index before testing the
limit. A proof removes the assertion but leaves the length comparison.
A scalar fill can pass this calculation when it reads only the length
of the destination and copies of the index. The original header still
runs after the fill. A live assertion, use of the index as the item,
extra work in the loop or another clause keeps the scalar loop.

- The planner test expected one fill and found none. All eight focused
  tests passed after the change. They include an invariant that fails
  for long lists and a body that prints the index.
- Six variants proved all 61 checks. Both native modes and a reference
  agreed at seven sizes from 1 to 9,102. MIR matched at 127. The normal
  build used a fill with either operand order and a parameter as the
  repeated value. The build retaining proved checks kept every loop.
- With the same runtime and a proved length invariant, the sparse probe
  of eight million integers took 0.040 times the prior wall time and
  used 0.194 times the peak memory across 33 alternating pairs. This
  combines bulk filling with the allocator's handling of untouched
  pages. It compares two builds of the same annotated Aura program.

## Narrow Integer Sorts

An unboxed int64 list with at least 16,384 elements can use two stable
radix passes. The keys are offsets from the minimum. Two 11-bit digits
cover spreads below 4,194,304 even across zero. The temporary allocation
uses four bytes per item and 16 KiB for both histograms. Larger spreads,
lists exceeding the counter width, monotone inputs and a failed scratch
reservation leave the comparison sort in place. Equal inputs need no
work.

- An isolated trial favored two passes on narrow ranges. Wide ranges
  that needed more passes and already sorted sequences favored the
  comparison sort. The regression test failed on the missing helper.
  All 21 list sort tests passed, including ranges near both signed
  limits, snapshots, reverse sorts and rejected sizes and spreads.
- The Aura probe proved all 16 checks. Three order statistics matched an
  independent reference at seven sizes. At 350,000 values the program
  took 0.730 times the prior wall time with an interval of 0.710 to
  0.772 across 67 pairs. In 101 record sort pairs the time ratio was
  0.983 with an interval of 0.953 to 1.001. The CPU ratio was 0.980
  with an interval of 0.966 to 0.991. The older build included the
  experimental decimal reader. Neither sort reads numbered keys.
- A separate compiler trial prefetched a later element of a checked
  list of handles. It did not establish a speedup. The SQL engine and
  spreadsheet took 1.008 and 0.985 times the control over 51 pairs each.
  Both intervals included one. No prefetch code ships.

## Case Conversion Of A Borrowed Word

A borrowed string of up to eight bytes can use one word for case
conversion. The runtime first checks every high bit. Given ASCII,
adding either threshold bias cannot carry to a neighboring byte.
The high bits of the two sums differ exactly for letters in the range
to change. Toggling one bit of those bytes produces the result. Longer
strings and Unicode use the checked string conversion.

- The test could not find the one-word operation at first. It varies
  every byte at every position through eight bytes in each direction,
  checks non-ASCII rejection and compares with the standard conversion.
  All 14 focused tests passed, including the string size limit.
- Word frequency took 0.896 times its previous wall time over 49
  alternating pairs. The interval was 0.856 to 0.940. The CPU ratio
  was 0.899. A borrowed case probe took 0.716 for short ASCII, 0.829
  with longer ASCII words included and 0.988 for mixed Unicode over
  39 pairs per input. The last interval included one. The probe's
  addition remains runtime-checked because the verifier does not
  model the length after case conversion.

## Comparison Under Concurrent Load

At `a00b24b2` the 34 programs matched their check and timing outputs
in all four builds. With compiler tests running on the same host, 11
rotations gave these ratios of median wall times. Each program counts
once. The six scheduler-sensitive programs ran without CPU affinity.

| Build | Checked Rust | Wins | Worst | Release Rust | Wins | Worst |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Source cutoff | 1.194 | 9 | 3.180 | 1.332 | 8 | 3.277 |
| Branch | 0.939 | 25 | 1.844 | 0.925 | 22 | 1.807 |

Excluding the five loopback programs gave 0.942 and 0.915 for the
branch. The browser was slowest against checked Rust and SQL against
release Rust. The branch took 0.720 times the cutoff across all 34.
The key-value server alone took 5.12 times the cutoff in this run.
Do not infer a network advantage from these timings.

Among the 28 pinned programs the median slowdown against the earlier
quiet comparison at `4666be60` was 1.35 for the unchanged checked Rust
binaries, 1.44 for release Rust and 1.50 for the cutoff. The branch
ratio was 1.38. An isolated comparison is needed to distinguish changes
in the programs from changes in the host.

## Inline Dependency Rows

A link-time experiment stored up to two, six or fourteen integers
inside each row descriptor. Longer rows kept the original pointer.
All four layouts agreed at five spreadsheet sizes. The original
16-byte descriptor won at all three timed sizes. At 1,200 rows, 47
rotations gave 75.98 ms for the control and 78.71, 78.08 and 82.73 ms
for the larger descriptors. The row layout stays unchanged.

## Small Counter Allocation Experiment

Placing the eight short counter slots in the dictionary's existing
allocation removed one allocation. The first test found the keys
outside it. With inline slots all 82 collection and counter tests
passed. A four-key create, update and read probe proved all 18 checks
and took 0.983 times the previous wall time over 39 pairs.

The interpreter took 1.087 times its control over 61 pairs. Its
interval was 1.071 to 1.101. The wall time intervals included one
for the cache, ledger, word count and SQL over 31 pairs each. The
branch keeps the smaller outer allocation and separate counter slots.

## Write Replacements Into Reserved Space

Check the size of a literal replacement chain before changing the
output, even when a pending join has failed. This pass records the
first change and the exact byte count. The join reserves the separator
and escaped part together. Replacement then writes into that space.
An unchanged part needs one copy. A replacement that exceeds the
limit runs the original call so the failure belongs to the helper.

- The new test needed the size and write operations. It checks the
  output bytes, ASCII bit, allocation address and capacity for inline,
  Unicode, repeated and long strings. It also checks overflow before a
  write. All 141 focused runtime tests passed.
- Release and retained-check builds matched MIR on 3,200 inputs.
  Both large failure probes kept AU4005 and the diagnostic message.
  Neither diagnostic had a source span. The first named `escape`
  and its callers. The other named `render` and its caller.
- Short and longer escaping probes took 0.807 and 0.852 times their
  previous wall times across 39 alternating pairs each. Plain text
  took 1.009 and its interval included one. The probes call the
  existing fixture helper. Five checks proved. An extra assertion
  about output length did not prove because the verifier does not
  model the length after replacement. The harness checked the byte
  length against independent replacements for all three inputs.
- The template renderer took 0.959 times its control over 49 pairs.
  The wall time interval was 0.945 to 0.984. The CPU ratio was 0.959.
  The intervals included one for Markdown, the browser, word count
  and SQL. These timings shared the host with compiler tests.

## Two Compiler Experiments

A second attempt at the regex state transition checked list shapes
and available capacity before changing a mark or appending. It
resumed the original function on the first guard failure. All four
variants agreed with the control on five inputs. At 5,000 lines the
inline transition took 165.79 ms against 170.24. At 18,000 lines it
took 610.17 ms against 612.96. The single-iteration version took
172.88 and 655.34 ms. The small gain varied with the input and the
placement of the call. The compiler keeps the existing method call.

For unsigned products with both factors bounded by a modulus of the
form `2^k - 1`, a shift and mask can fold the high bits into the low
bits. The prototype checked the range of each input, including every
incoming value of a loop variable. Nine programs agreed on both
inputs. Median paired wall times across programs were 1.008 and 1.012
times the control for one fold and two folds. CPU ratios were 1.010
and 0.993. LLVM keeps choosing the instruction sequence for remainder.

## Borrowed Keys In A Numbered Dictionary

A private dictionary with an index of decimal suffixes can read a
borrowed key before entering a runtime boundary. It checks the complete
prefix, spelling, position and live entry. A valid miss returns zero and
a separate flag. This leaves every integer available to the dictionary.
Shared dictionaries, other layouts and invalid UTF-8 take the general
path, including its locking and diagnostics.

- The test initially lacked the private read. All 23 focused tests
  passed, including shared access, both integer limits, Unicode, leading
  zeros, a trailing zero byte, invalid UTF-8, misses and a snapshot.
- In 41 pairs, 2.5 million successful and unsuccessful reads took
  0.820 times the previous wall time. All eleven checks proved. The
  harness checked that the object called the borrowed-key operation.
- The cache took 0.935 times its control over 89 alternating pairs. The
  interval was 0.909 to 0.967. The paired CPU ratio was 0.937. In 29
  pairs each the intervals included one for the ledger, SQL and word
  count.

## JSON Object Lookup Experiment

A temporary offset table in each object recorded its first key per
bucket. Each read still compared the full key. Nested values,
collisions, missing keys and all 97 focused tests passed. All nine
checks proved on a probe with 2.5 million field reads. Its median
wall time ratio was 0.996 across 51 pairs. The intervals included
one for the probe, JSON round trips and the document database.
Dropped the table.

## Copying Text From Dictionary Lookups

A lookup that returns its matched payload in a box can copy a string
directly into that box. A string has no nested arrays to copy or
variant shape to register. The result owns its text even when the
original dictionary entry changes.

- The regression test saw eight calls to the general copy routine.
  All seven focused tests passed after the change. A separate program
  replaced entries after reading them. All 144 results agreed with
  the expected strings in MIR and both native modes. The program had
  no proof obligations.
- A probe with 1.5 million reads took 0.867 times the previous wall
  time in 39 alternating pairs. The interval was 0.819 to 0.919.
  The CPU ratio was 0.867. All eight checks proved. Template rendering
  took 1.009 times its control in 57 pairs. The intervals included
  one for it, SQL, the browser and the document database.

## Deleting Consecutive Integer Keys

A dictionary whose integer keys once formed a run can keep looking
them up by offset after a removal. A hole already answers a miss.
Track the number of live entries separately from the next physical
slot. Appending the next key can extend the run. Reinserting a key
into the middle must preserve insertion order, so it builds the
usual table and appends. Compaction also switches to that table.
Building it walks only occupied slots. If a generic read already
built it, deletions remove the key from both indexes.

- Two tests first saw an index allocation. All 141 focused tests
  passed with the new representation. Cases include deletion from
  a copied dictionary, a cached table, typed keys, signed endpoints,
  compaction and insertion order. A separate program proved all 14
  checks. MIR and native builds before and after the change matched
  an independent count for 30 sizes from 1 through 2,051.
- The timed program inserts 150,000 string values, deletes every
  seventh entry starting at three and probes 1.8 million keys. In
  33 quiet pairs it took 0.716 times its control with an interval
  from 0.685 to 0.747. The CPU ratio was 0.718. Median peak memory
  fell from 25,344 to 20,996 KiB. The intervals included one for
  SQL, the ledger and the cache.
- Under load the document database took 1.103 times the control
  across 41 pairs. In 61 quiet rotations with the control and two
  later builds, this change took 0.986 times the control. The wall
  time interval ran from 0.912 to 1.013. Its CPU ratio was 0.989.
  A later build including the replacement change took 0.991 times
  the control. The slower result did not repeat.

## Reading Short Keys From Heap Storage

A trial gave each counter representation an explicit tag and let a
recursive leaf read a short key from a string on the heap. The
first test missed an empty key. All 86 focused tests passed after
the change. In 61 pairs the interpreter took 1.068 times its control
with an interval of 1.028 to 1.109. The small dictionary probe took
0.994 times its control across 39 pairs. Dropped both changes.

All 3,452 compiler library tests passed on the build before the
dictionary join work. A quiet repeat of the string result copy
took 0.872 times its control over 31 pairs.
In this repeat the template renderer took 1.033 times its control
with an interval from 1.028 to 1.042. Compare the full renderer
against both controls when evaluating the join.

## Joining Text From Dictionaries

A helper returning a cloned text entry from a borrowed dictionary
can feed an append-only join directly. A second form matches the
result of a lookup and clones the entry in a fallback dictionary on
a miss. The compiler checks the key, both return paths, parameters,
releases and the single use of each result. It can also recognize
a call to a literal replacement helper before the append.

The runtime copies the text while the dictionary is borrowed.
The append never exposes the bytes or modifies the dictionary.
It checks replacement sizes before writing. A missing entry,
shared access, an active builtin limit or a real list passed from
another caller goes through the original call sequence. Debugging,
task safepoints and freestanding builds retain the calls.

- The compiler test first found no direct append. The runtime test
  lacked the operation. All twelve focused compiler and interface
  tests and three join tests passed. Repeated reads with a fallback
  produced 109 boxes at 100 iterations and 19 at ten before the
  change. The representation test now finds equal counts. All boxes
  were freed.
- The fixture checks writes visible after an append, an empty part,
  a real list and Unicode. A generated case compared 1,156 rows and
  2,552,992 bytes against an independent implementation. MIR and
  both native modes agreed. The two missing-key tests reported
  AU4003. Oversized replacements and joins reported AU4005.
  Native spans, messages and frames matched the originals.
  The fixture leaves two key presence checks runtime-checked.
  An arbitrary input dictionary can lack the requested key.
- At 10,000 pages the renderer made 840,000 direct appends from
  dictionary entries. Box counts fell from 1,920,050 to 1,080,050.
  Both runs freed every box. Retains fell from 600,000 to zero.
  Across 51 pairs it took 0.823 times the previous wall time with
  an interval from 0.768 to 0.849. It also took 0.886 times the
  build before the string copy change in 45 pairs. That interval
  ran from 0.856 to 0.963.

## Comparison After Dictionary Joins

At `33f5a704`, all 34 check and timed outputs agreed with the cutoff
and both Rust profiles. Eleven rotations ran without concurrent
builds. The harness pinned 28 programs to CPU 4 and let the host
schedule the six programs that use multiple workers.

| Baseline | Median ratio | Wins | Median without five loopback programs | Wins without loopback |
| --- | ---: | ---: | ---: | ---: |
| Checked Rust | 0.815 | 24 | 0.796 | 21 |
| Release Rust | 0.823 | 23 | 0.823 | 20 |
| 0.19 cutoff | 0.707 | 27 | 0.671 | 25 |

The 95% intervals from 3,000 resamples of whole rotations within
each program were 0.784 to 0.858 for checked Rust and 0.789 to 0.866
for release Rust. They describe this set of programs and this host.
The browser took 1.730 times checked Rust. The spreadsheet took
1.894 times release Rust. Those were the highest point estimates.

The key-value server took 1,785 ms against 322 ms at the cutoff and
1,788 and 1,790 ms for Rust. Both Aura builds have moved between
those two timing groups on this host. Keep this case in the totals
and report its variability.

## Literal Dictionary Writes

An indexed assignment with a string literal key passes the literal
bytes to the existing view setter. The dictionary owns a key on
insertion. Updating a slot needs no copy. A value expression can
call other functions without shortening the literal's lifetime.

- The regression first counted 200 clones at 100 iterations and
  20 at ten. The counts agree after the change. Both representation
  tests and nine compiler and interface tests passed. MIR and both
  native modes agreed on 320 results with empty, long, Unicode and
  zero-containing keys. The programs wrote booleans, integers,
  strings and lists before and after copying the dictionaries.
- All eight checks proved on a probe writing an integer and a string
  one million times. Wall time fell to 0.822 of the control over
  39 pairs, with an interval from 0.784 to 0.849. At 1,000 iterations
  the clone count fell from 2,001 to one.
- At 10,000 pages the template renderer cloned 630,000 fewer keys.
  Every box was freed. The 61-pair interval for wall time ran from
  0.985 to 1.060. The intervals also included one for the document
  database, SQL engine, LRU cache and interpreter. Compiler tests
  ran on other cores.

## Local Joins Of Dictionary Text

A private list that collects dictionary text for a literal join
can use the same buffer as an append-only parameter. The compiler
checks the subscript's loan, the clone, each use of the temporary
and the end of the loan. It also accepts the same read in a borrowed
helper and an optional helper that replaces literals. A prior entry
probe, an observed intermediate value or a contract on the helper
keeps the ordinary read.

- The first compiler run found no direct append for a local list.
  The allocation test first counted 506 boxes at 100 iterations
  and 56 at ten. The counts agree after the change. All 16 focused
  compiler and interface tests and three representation tests passed.
- Both native modes and MIR agreed with an independent implementation
  on 3,468 rows and 2,337,976 bytes. All five diagnostic comparisons
  preserved the code, message, span and native frames. Three missing
  entries reported AU4003. Oversized replacements and joins reported
  AU4005. Both native modes also passed the 1,156-row comparison for
  joins through a mutable parameter.
- The fixture keeps three key presence checks at run time. The
  timing probe proved four of five checks. Its dictionary parameter
  can also lack the requested key.
- A probe that appended the raw and escaped values 10,000 times
  reduced allocations from 50,008 boxes to eight. Both versions
  released every box. At 350,000 iterations the probe took 0.482
  times its control in 43 alternating pairs. The interval ran
  from 0.454 to 0.503. Compiler and runtime tests ran on other cores.

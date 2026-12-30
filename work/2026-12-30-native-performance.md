# Native Performance

## Goal

Speed up ordinary Aura programs on `codex/0.20-optimization`, starting at
`d99a2145`, the source cutoff recorded for the 0.19 preview. Preserve checked
arithmetic, ownership, evaluation order and proof obligations.

Measure the same 34 programs with the repository's checked Rust profile and
with release Rust. Aim for a median time ratio of at most 1, at least 18
wins and no program above 2. Measure direct generator reductions against
plain loops separately, with a target ratio of at most 1.10.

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

A dictionary with 256 to 65,535 integer slots can keep a 16 KiB table of
candidate slots. It checks the key before accepting a candidate. A miss
still goes through the keyed index. Both the sequential search and the
candidate table require unique keys. The collection and formatting tests
pass, including duplicate keys and stale slots after deletion.

The 33 focused compiler tests pass. The broader compiler run found a
test that required two closures for an immediately consumed generator.
It now checks that case and a stored generator separately. The example
walk exceeded the local per-example budget while other tests ran. Repeat
it with the repository's hosted budget.

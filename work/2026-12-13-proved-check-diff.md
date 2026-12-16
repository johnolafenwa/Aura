# Comparing Proved Check Removal

Exercise check removal before changing the release default. Compare
checked native, native with proved checks removed and MIR. The report
labels every skipped case and gives the first difference for a mismatch.

The driver reads schema 2 JSON and builds only with verification enabled.
A pull request runs a fixed sample. The weekly workflow scans run-pass
fixtures and examples, generates boundary cases and saves a report per OS.

## Verification

The Python driver and generator tests pass. The release metadata, binary
size and generated manual tests pass. On Linux, the fixed fixture and
example selections agree across the three runs. The generated traps
retain AU4002 and AU4004. Running the whole corpus on each hosted platform
remains a weekly check.

The local sample passed all 22 comparisons, with 102 checks removed.
Verifying a package can rewrite its lock file. Verify a private copy of
the examples tree so those updates stay out of the checkout. The workspace
example passed from the copy. Its helper was reported as a support module.
The raylib game took 175 seconds to verify under concurrent load. The
stable sort fixture took about nine minutes to build with check removal.
Verification and building have a 30-minute watchdog per command. The
pull request job still has a 15-minute limit for the whole sample.

The full sweep found `missing-union-tag-proof`. With check removal,
`class_pattern_generic_union.au` fails to build with AU2999. The exact
failure is tracked in the driver. See the
[reproduction](../architecture_docs/81-proved-check-diff-design-checkpoint.md#missing-union-tag-proof).
Remove the entry when the compiler accepts the program.

The sweep also found `wrong-key-after-bounds-removal` in
`dict_remove_keeps_order_with_gaps.au`. The driver expects the one
recorded change to standard output. The
[small program](../architecture_docs/81-proved-check-diff-design-checkpoint.md#wrong-key-after-bounds-removal)
shows the discrepancy with two keys and one proved index.

An owned match on a tuple also fails the removal build with AU2999.
The driver tracks `missing-tuple-union-tag-proof` separately. See the
[tuple example](../architecture_docs/81-proved-check-diff-design-checkpoint.md#missing-tuple-union-tag-proof).

The yield example prints two tasks in an unspecified order. With the
default worker count each run printed a different interleaving. Set
`AURA_WORKERS=1` for this example's three executions. All five repeated
comparisons matched without changing the output or sorting lines.

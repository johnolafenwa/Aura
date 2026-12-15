# Proved Check Differential Tests

Check the pull request sample and weekly corpus after merging the tooling
and main branches. Keep compiler findings as named expected failures.

## Comparison

A regression test showed that converting CRLF to LF hid a change to standard
output. The driver compares the bytes each process writes. It still reports
the first differing offset, exit status and trap code.

The weekly job discovers 1,093 run-pass entries and 230 example files at
this revision. The fixture runner reads the same top-level files. Nested
fixture directories hold imported modules. The generator adds 16 programs,
including 12 signed and unsigned integer cases from 8 to 128 bits and the
native word size. Each platform uploads its own report.

## Verification

The 25 Python tests, Rust formatting and Clippy pass. The Linux watcher test
passes. In the earlier macOS job the same watcher test passed and then
failed at the idle timeout assertion. This branch leaves the runtime unchanged.

On Linux the fixed sample passed all 22 comparisons in 4 minutes 59.818
seconds with 102 checks removed. The overflow and zero divisor cases
retained AU4002 and AU4004. The host contract test, all 1,256 documentation
examples and the generated manual check passed.

## Follow-Up

The [three reproductions](../architecture_docs/81-proved-check-diff-design-checkpoint.md#missing-union-tag-proof)
still show the two missing tag proofs and the incorrect dictionary key.
The full fixtures matched their named expected failures. Keep those entries
until the compiler fixes land. Check the weekly artifacts on Linux, macOS
and Windows after integration.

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

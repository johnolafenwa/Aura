# File and Data Module Contracts

## Goal

Give callers bounds for file and data operations. Keep recoverable
errors and avoid new checks on individual pixels or streaming chunks.

## Changes

- Added declarations for fs, sqlite, zip, tar, image and tz. Added
  source clauses, caller tests, a boundary test for each module and
  an [image example](../examples/io/image_contracts.au).
- Tested the extra cost of a checked call on each pixel. See
  [checkpoint 43](../architecture_docs/43-data-module-contracts-design-checkpoint.md)
  and [ADR-0199](../architecture_docs/decisions/0199-data-module-contracts.md).
- Kept the checks on `Image.filled`, `get` and `set`. The baseline reports
  all three failed. The verifier cannot relate list repetition to the
  length of the output. A caller can also supply invalid coordinates or
  inconsistent public fields. These functions are trusted and still check
  dimensions, coordinates and list accesses at run time.

## Verification

Before the change the caller test failed for both permission and row
facts, image sample count and UTC offset. The two archive calls had no
limit check. The new tests require a proved check for each caller.

Formatting, the eight binary-size script tests and twelve identity tests
passed. The npm audit passed. The Rust dependency audit found three
advisories against the existing serde_json 1.0.149 lock entry and asks
for 1.0.157 or later. This change adds no dependencies.

## Follow-up

The verifier needs a way to name an `Ok` payload in a clause before a
caller can use bounds on the size of a file copy or the dimensions of
a decoded image. Check conversion of unsigned archive sizes before
adding any nonnegative size guarantee. No memory mapping code changed.

The native boundary rejects a narrowed payload projection from a returned
optional field. The mode constructor therefore promises that its mode is
present. The read-only constructor still preserves the supplied flag.
A regression test lowers all six library imports and checks native
boundary validation.

A reduced test reproduced the missing tag proof before this adjustment
and passed with the presence check. All six original caller and boundary
cases passed, as did the example and the host file checks. The runtime
library suite passed all 1,900 tests with temporary files on tmpfs.
The workspace filesystem had failed the in-memory file-read test.

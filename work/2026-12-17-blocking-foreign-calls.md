# Blocking Foreign Calls

## Goal

Allow C calls to wait without holding a scheduler worker. Preserve the
ordinary calling convention, mutable writeback and thread affinity for
unmarked calls.

## Changes

- Added the trailing `blocking` clause and AU4100 for incompatible
  callbacks and automatic destructors. See
  [ADR 0276](../architecture_docs/decisions/0276-blocking-foreign-calls.md).
- Sent the C invocation to the blocking I/O pool. MIR lends its marshalled
  values. Native code lends a frame to a generated function with the C ABI.
  Teardown joins a running borrow before it can reset a task's stack.
- Added `examples/packages/ffi_blocking` and a one-worker test that waits
  for a sibling before writing the input that releases C's `getchar`.

## Verification

The base compiler rejected the example at `blocking` with AU1101.
The example's contract proved. Both backends passed the one-worker
getchar test and the example. Six blocking CLI tests, 95 compiler FFI
tests, the focused parser and compiler tests, 200 language server tests,
41 documentation examples, formatting and all 12 identity tests passed.
The runtime unit suite passed all 1,921 tests with a memory-backed
temporary directory. The default overlay file system failed the cached
file read test because it did not support the requested nonblocking read.

## Limits

The declaration trusts the library's thread safety and pointer lifetimes.
Aura cannot stop an accepted C call. A stuck library can delay shutdown.

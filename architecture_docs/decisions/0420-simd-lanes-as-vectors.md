# ADR-0420: Lane values run as vectors, and their range is checked once

Status: Accepted.

## Context

A loop such as `total = total + F32x8.load(xs, i) * F32x8.load(ys, i)` took 13 times
as long as the same loop in Rust. A lane value is a record of floats, and a load is
one element read for each lane. Three things followed:

- Each lane checked its index and the form of its list. A loop with so many branches
  is too large for LLVM to copy without them, and LLVM joins no lanes across a branch.
- The guard of a stepped loop asked for `n + 7` elements where the last load ends at
  `n`, so the checks stayed even where `n` is a multiple of 8.
- LLVM pairs lanes by the shape of the sum after the loop, so the loop reordered the
  lanes it loaded in every pass. It also carried `float32` totals as doubles.

## Decision

- Native code tests the lanes of a load or store once: the list keeps scalars, the
  first index is not negative, the last lane is inside, and a list that is written is
  not shared. Where the test fails, each lane runs as a runtime call, so the report,
  the lane that stops, and the lanes written before it stay as they were.
- The list may be a local or a field of one, such as `self.weights`.
- The guard of a loop that steps by a multiple of a power of two uses the last value
  the counter reaches.
- A loop that only reads a list in a field keeps the list's address and length also
  where the function only borrows the instance. Others may read it, and none can
  change it before the borrow ends.
- Two steps before LLVM's own passes give lanes their order. Each lane method of a
  float class is rewritten to compute on one vector, and lanes that a loop carries
  become one vector. Freestanding objects are left alone, because vector registers may
  not be set up there.

## Alternatives

- A vector type in the native code generator. It would touch every place that passes,
  stores, and prints a record, for the same machine code in these loops.
- LLVM's pass options. None of them keeps the order of the lanes.

## Consequences

- Each lane computes the same operation as before, so results have the same bits.
- 256 numbers through `F32x8` take 35 ns, before 255 ns.
- Integer lanes are not joined. They stop the program when a sum overflows, and each
  lane needs that test.
- `load_array` and `store_array` still check each lane.

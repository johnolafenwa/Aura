# ADR-0410: Hosted programs keep 128-bit integers in two words

Status: Accepted.

## Context

Every `int128` and `uint128` operation of a hosted native program was a runtime
call on boxed values and took 230 ns or more. Freestanding builds already kept
such an integer as a record of two words, low word first, because they have no
runtime.

## Decision

- Hosted builds use the same record and the same always-inlined arithmetic
  (`freestanding_i128.ll`).
- The runtime does not know the record. A value gets a box where it crosses to
  the runtime: list and dictionary elements, tasks, function values, unions held
  in a box, and printing.
- A failed operation repeats itself through the boxed operation and a boxed
  cast, in a cold block. The runtime then stops the program with the message, span
  and frames it always had, so no diagnostic is written twice.
- Division and remainder call one runtime entry on words.
- A thunk, which a task or a function value calls through, boxes and unboxes the
  record like any other place.

## Alternatives

- A 128-bit scalar kind next to `int64`. It would let lists keep the integers
  unboxed, and would touch every place that assumes a scalar is one word.

## Consequences

- Arithmetic takes 1 to 12 ns.
- A `list[uint128]` still keeps boxes.
- Wrapping and saturating methods use the same two-word arithmetic. Only a shift
  whose count is out of range calls the runtime, which reports it.
- The differential test compares every operator on edge values, with its failures,
  against the interpreter.

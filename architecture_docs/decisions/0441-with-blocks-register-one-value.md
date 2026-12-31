# ADR-0441: A `with` block registers its object without copying it

Status: Accepted. Extends ADR-0394.

## Context

A `with` block on a class registers the object, so its `__exit__` runs when a
failure or a cancellation ends the block. For a small object in a loop, one block
took about 4,900 instructions, and the `with_block_cleanup` feature test ran 16
times as long as Rust. Most of that was not the registration itself:

- each registration, and each refresh of one, made an argument buffer in two
  calls;
- the normal exit calls `__exit__` after the block has ended its registration,
  but still copied the whole object for a sink nothing would read, and refreshed
  the registration that was gone;
- a method called on a field, such as `slot.used.add(1)`, was called on a copy of
  the field.

## Decision

- One runtime call makes a registration hold the object, or makes a new
  registration. It replaces the calls that built the buffer.
- Sinks and refreshes for a `with` place are made only while it is registered.
  Generated code tests that before the work, not after it.
- A method that only borrows its receiver is called on the box where the object
  keeps the field, when the call passes nothing the callee could change the object
  through. This is the rule arguments already followed.
- Copying a `sync` handle copies one reference, without the walk that nested
  values take.

## Consequences

- No source change is needed. `__exit__` runs on the same values, in the same
  order, on every way out of the block.
- The second and third causes affected any call on a field, and any `mut self`
  call on a `with` object, so programs without a `with` gain from the third.
- The object itself is still made in a box, and its registration takes one
  allocation.

Completion: the `with_blocks_that_change_their_object` and
`fields_lent_to_their_methods` run-pass fixtures. Measurements are in the
[work note](../../work/2026-12-31-derived-sorts-and-with-blocks.md).

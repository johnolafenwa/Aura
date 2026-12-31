# Objects Inside Objects

How generated code uses an object that another object or a list holds, without
a copy. The decisions are [ADR-0395](decisions/0395-objects-in-fields-are-lent-where-they-lie.md)
and [ADR-0396](decisions/0396-reads-and-writes-inside-list-elements.md).

## Where an Object Lies

| Held by | Kept as | Lent as |
| --- | --- | --- |
| a field of a class | bytes in the outer block | a kept box that names those bytes |
| a field of a generic class | a value | the value, taken out for a `mut` call |
| an element of a list | a box in the list's slot | that box |
| a plain record in a list | bytes in the list | its words, or its address |
| a list, dict, set or `Array` in a field | a box in the field's slot | that box |

## The Passes

All run after validation, so `aura run`, the proofs and the MIR checkers see
none of their work.

1. `borrow_nested_reads` (`native_codegen_nested_reads.rs`) turns a chain of
   copies into loans and lends.
2. `lend_inline_objects` (`native_codegen_inline_lends.rs`) lends inline
   objects to calls.
3. `native_element_loans` (`native_codegen_element_loans.rs`) picks the loans
   the emitter follows to an address.

A lend whose object is out of its layout falls back to the runtime path, which
does what the code did before.

## What Must Hold

- A followed loan keeps an address. While it lives, nothing may move the box
  or the bytes there. A nested loan that misses walks from the root through
  the runtime. That walk changes boxes in place, and it keeps an unboxed list
  unboxed.
- A box lent to a `mut` parameter comes back as the same box
  (`box_keepers`).
- After a failure, a cleanup or a drop hook must find every field in place
  (`may_empty_place`).

## Gaps Left

- A union in a field is copied for each call.
- After a failure in a `mut` call on an inner object, a drop hook of the outer
  one can see the inner object as it was before the call. The interpreter
  shows the partial change. This was so before these passes.

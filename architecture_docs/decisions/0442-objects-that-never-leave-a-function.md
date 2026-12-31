# ADR-0442: Objects that never leave a function

Status: Deferred. A design, not built.

## Context

The `object_default_fields` feature test makes two small objects in each round of
a loop, reads their fields, and drops them. It runs 79 times as long as Rust,
which removes the objects. In Aura each takes about 620 instructions to make, read
and free. The text default itself is shared by every object and costs little.

## The design

A pass over MIR would replace an object that a function makes and that never
leaves it by one local for each field. A function that only reads fields of a
parameter would get a second form that takes those fields.

The pass would have to leave alone a class with a drop hook, an object a closure
captures, an object used whole (stored, returned, compared, printed or passed to a
function that does so), and one whose field is lent for writing. The second form
of a function must keep the first one's name in traces. Fields that hold values
need the releases the object's drop makes, at the same points.

## Why it waits

- **Few programs gain.** An approximate scan of 270 programs of the Rust
  comparison suite found 12 with such an object in the block of a loop. In six of
  the seven feature tests among them it is one long-lived object or a SIMD value.
  Of the five real programs, two might gain a little. They were not timed. The scan
  did not count classes with an `__init__` of their own.
- **The cost is high.** The pass is an estimated 600 to 900 lines, changes who
  owns what, and needs every fixture and the memory checks.
- Making and freeing an object more cheaply would help every program that makes
  many, so that is looked at first.

## Consequences

- `object_default_fields` stays slow, and the suite reports it as it is.
- The design is taken up again when real programs show the pattern.

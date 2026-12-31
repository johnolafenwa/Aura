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
  many. That was measured first, and is set aside as well (below).

## What one object costs

One object with an `int64`, a `float64` and a third field, made, read and freed,
against a boxed Rust struct. Times are the best of three runs of 3 million
objects on a 4-CPU cloud machine; instructions were counted with callgrind.

| Third field | Rust | Aura | Time |
| --- | --- | --- | --- |
| none that needs memory | 9.5 ns, 172 instructions | 0.4 ns, 8 instructions | not allocated at all |
| `str` from a literal | 19 ns, 334 | 31 ns, 598 | 1.6x |
| `list[int64]` of two | 18 ns, 340 | 32 ns, 860 | 1.8x |

Of the 598 for text, `aura_direct_instance_new_typed_boxes` takes 189, the
generated code 70 and the release 53. Freeing the fields and the block takes
about 175, and setting up the field list and the text about 80. The list adds
about 260: 102 to make it, and most of the rest to enter it in the task's list
of owned values and take it out again.

Three cuts were seen, and none was built:

- build the object in its block, not through copies;
- free the fields directly when all are numbers or text;
- put a new list straight into its field, without entering it as an owned value.

Together they might bring 598 to about 400 and 860 to about 600, or 5 to 10 ns
an object. That is an estimate. It is little for a change to the code that decides
when memory is freed, so count the programs that spend real time here first.

## Consequences

- `object_default_fields` stays slow, and the suite reports it as it is.
- The design is taken up again when real programs show the pattern.

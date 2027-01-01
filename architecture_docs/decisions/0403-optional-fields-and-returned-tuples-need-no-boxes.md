# ADR-0403: Optional fields and returned tuples need no boxes of their own

Status: Accepted.

## Context

A field of type `Node | None` held a box for the union, and the union held the
box of the node. A function that returned `(Node | None, Node | None)` made a
box for the tuple and one for each union, and its caller emptied and freed all
three. A program that splits and joins a tree did this at each step, and found
each field by its name.

## Decision

**Optional fields.** A class field of `None` or one member that lies in a box is
that member's box, or null for `None` (`LayoutKind::Optional`). The member is a
class that is not `copy`, an enum, a `str`, or a generic type such as a list.
Tuples, scalars, `copy` classes, callables, and types that can hold an owner with
a drop hook keep their old form, and so does a union of more members. The runtime
shows such a field as the union it stands for, and reads it without a copy.

**Tuple slots.** A local of a tuple type that is only built, moved whole, taken
apart and released is kept as the words of its elements, when an element is a box
and the tuple takes at most eight words. A function whose every `return` gives
such a local back has a second body that returns those words. Callers that take
the tuple apart call it, as they do for `Result` (see
`native_codegen_result_slots.rs`). Every other use of the tuple makes the box as
before.

## Consequences

- A null optional field means `None` or moved out. MIR never reads a field after
  a move, so the two need no telling apart.
- A box in a slot belongs to the running task, and a box in a field to its
  object. Moving one between the two changes its owner, which takes a call to the
  runtime and no copy when nothing else holds the box.
- An object that several tasks share keeps its fields in a map, so generated code
  still has the old way as a fallback.
- An edit through an optional field by its name, such as `self.left.x = 1`,
  still takes the member out and puts it back.

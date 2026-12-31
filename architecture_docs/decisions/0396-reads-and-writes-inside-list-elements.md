# ADR-0396: Reads and writes inside list elements stay in place

Status: Accepted.

## Context

`contacts[c].points[k].x` read the element, then its list, then the point.
Each step made a value, so the list had two holders for a moment. A list with
two holders gives up its room for writes in place. The next write went through
the runtime, which moved the list of records to boxed values. The list never
moved back, and every later access was slow.

An `Array` in a field was copied out for each element read.

## Decision

- An element loan that begins inside another is followed to its place when it
  may write, not only when it reads. A list field of a loan's element is
  followed too.
- `borrow_nested_reads` runs on validated MIR. It states a read through an
  element as a shared loan of the element and a lend of the field. It applies
  only when straight-line code that calls nothing, and names nothing in the
  list, lies between the first element read and the last.
- A call that keeps a `mut` element's box gets the box in the list's slot.
- An object that an element holds inline, as in `bodies[i].pos.add(v)`, is
  lent from the element's box like one in a local object's field (ADR-0395).
  The loan of the field becomes a loan of the whole element.
- An object made only of scalars is passed as words. It is read from the
  element before the call and stored after one that may change it.
- The overlap rule counts the place inside an element that a constant index
  names. `push(bodies[0].pos, bodies[0].vel)` lends two places that are apart.
- An access to an `Array` in a field lends the field's box.
- A runtime write inside an unboxed list copies the element out and stores it
  back. The list keeps its form.

## Alternatives

- **Teach the emitter each shape of nested read.** It has several already. A
  loan covers them all with code that exists.
- **Rewrite during lowering.** `aura run` and the proofs would see the loans,
  and every checker of MIR would need the new rule.

## Consequences

The order of checks and their messages stay as they were. Rows of a list of
lists that are only read keep their own forms and are left alone.

A loop such as `for row in mut rows` moves the elements of `rows` into boxes
of their own at the first loan that misses, instead of after misses on an
eighth of the list. The loop is to reach every element, so it pays for the
move once. The loan then looks for its element again.

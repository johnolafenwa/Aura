# ADR-0426: Collections in objects are read and written where they lie

Status: Accepted.

## Context

[ADR-0395](0395-objects-in-fields-are-lent-where-they-lie.md) lends an object in a field to
the call that uses it. Some shapes around it still copied or counted a value
for each access:

- `view rows = self.rows`, then `rows[i]` in a loop: each read took a new
  reference to the list and gave it back.
- `items[i].name.len()`, `jobs[i].inner.tags[0]` and `d["k"].id`: the read
  copied the whole element or entry first.
- `children[i].contains(point)`: a method that takes a copy class copied the
  element, whose lists it then shared.
- `self.table[i, :] += row`: the write took a second reference to the Array.
  An Array with two holders is copied before a write, so each row write
  copied the whole Array.

## Decision

Three steps run on validated MIR, in hosted builds, before the ones of
ADR-0395:

- `hold_views` gives a shared view of a list, dict or set in an object a
  local of its own. It holds the box of the viewed collection without a
  reference, because nothing can change or free a viewed collection. Where
  generated code cannot reach the box, it holds one copy for the life of the
  view. A view that is read once keeps the old path.
- `open_elements` turns the read of an element into a loan of the element,
  and reads the text, collection or number in it through that loan. It does so
  only when nothing between the two could change the list.
- `borrow_nested_reads` lends an Array to every operation that writes some of
  its elements, in a field, a list, a dictionary or a `view mut`. The operand
  may be another field of the same object.

A loan of a dictionary entry is the address of the instance in the entry. The
interpreter and the verifier see none of these steps.

## Alternatives

- **Lend Arrays in the lending pass, with lists.** The pass moves the value out
  of its field, so it must refuse calls that name another field of the object
  through an alias. The native step leaves the field as it is.
- **Special forms for the shapes in the benchmark programs.** The same read one
  level deeper, or in a dictionary, would stay slow.

## Consequences

Reading or writing a value in an object costs about what it costs in a local.
The first reads of a list of objects that hold text still copy, until the list
changes to its boxed form. A loan on the way to a place the function returns
stays a loan, because the caller gets that path. A direct read of a list of lists in a tuple still
calls the runtime. Freestanding builds keep the copies.

`table[i, :] += row` reads `row`, as `table[i, :] + row` does. It used to move
a local `row`, so a second use failed to build.

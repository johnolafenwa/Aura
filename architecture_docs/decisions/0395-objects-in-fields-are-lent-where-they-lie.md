# ADR-0395: Objects in fields are lent where they lie

Status: Accepted.

## Context

A class keeps an object it holds inline: the inner object's fields are bytes
of the outer one's block. A call takes an object as a box. So
`self.inner.get(i)` copied the inner object into a new box for each call, and
a `mut` call copied it back. The copy shared the lists inside, so the first
write to one copied that list too. A loop over such calls took quadratic time.

A generic class whose type still names a type parameter has no inline layout,
but a `mut` call on an object in one,
such as `self.source.next()` in an iterator adapter, shared the lists the same
way. So did an insert into a dictionary field when an argument held an object.

## Decision

- `lend_inline_objects` runs on validated MIR and puts a `Lend` and an
  `EndLend` around a call that borrows an inline object, or takes it as `mut`.
  The callee gets a box whose list view names the bytes in the outer block.
  The function keeps that box and uses it again for the next lend.
- A `mut` lend needs a callee that hands back the box it was given. A callee
  that assigns or swaps the whole parameter would leave a box of bytes that
  are not its own. `box_keepers` finds the parameters that qualify.
- An outer object out of its layout is copied from and to, as before.
- A use of a generic class with its type arguments, such as `Deque[int64]`,
  has a layout and is lent like any other class. The runtime finds the layout
  of an object held inline by its type, not by its class name.
- Where a type parameter leaves the layout unknown, a `mut` method on an
  object in a generic class takes the object out of its field for the call. If a cleanup or a drop hook could see the empty field
  after a failure, it copies instead.
- The lending pass allows a `mut` lend when another argument holds an object.
  A `mut` borrow is exclusive, so only a callable could reach the place.

## Alternatives

- **Box every nested object.** Each read would load another pointer, and each
  object would cost an allocation.
- **Compile each callee a second time for inline objects.** Code size would
  grow with each method, and trait calls would still need a box.

## Consequences

A call on an object in a field costs a few loads and stores more than a call
on a local. Unions in fields still take the old path. Freestanding builds
keep the copies: they have no lent boxes.

# ADR-0415: Calls on trait objects use the object where its owner keeps it

Status: Accepted.

## Context

[ADR-0413](0413-calls-reach-elements-where-they-lie.md) made trait calls on
the elements of a local list use the box in the list. Five other forms still
copied the whole object for each call:

- a trait object in a field, as in `self.rule.next(x)`;
- a loop over a list of trait objects that a field holds;
- a trait object in a dictionary, as in `tools[name].call(x)`;
- `match event: case Click as click` on a list element;
- a method of a trait delegated to a field with `impl Counter for Page by
  visits`.

## Decision

- A method that only reads its receiver borrows the box in the field. The call
  may be passed only data beside it, so nothing it is given leads to the
  object that holds the field.
- A `mut self` method takes the box out of the field and puts it back. The
  field is empty during the call. A holder that a cleanup or a drop hook may
  read keeps its object, and the call works on a copy.
- A call that only reads an entry of a dictionary gets a box that borrows the
  block of the entry's object. The dictionary must belong to one thread, with
  entries no other dictionary shares. Otherwise the call reads a copy.
- A test for a class compares the access code of the object's layout. An object
  in no class layout is asked for its type by name.
- A matched object of numbers is read out as its words. Any other takes one
  more reference to the box in the list.
- A trait method whose implementation is known follows the rules of an ordinary
  method. Delegated methods are the main case.
- An object of numbers that another object holds is passed as its words and
  written back, for ordinary and trait methods.

## Consequences

- No source change is needed, and no program's output changes.
- A call that passes the object that holds the field, or a function value,
  still copies the receiver.
- A `mut self` call through a dictionary entry follows
  [ADR-0394](0394-keys-of-scalars-and-held-entries.md).

Completion: the `trait_objects_where_they_lie` run-pass fixture.

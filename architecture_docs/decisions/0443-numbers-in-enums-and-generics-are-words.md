# ADR-0443: Numbers in enums, unions and generic classes are kept as words

Status: Accepted.

## Context

A `Result[int64, int64]`, a `Pair[int64, float64]` and an `int64 | None` in a list hold
nothing but numbers, and each was a box. A program that made one per step made
and freed a box per step. Generic code paid it again: a loan of a `T` led to the list
for each use, and could not be passed as a number. A list of `int64 | str` copied each
text it read, and the end of a `match mut` arm built the variant again even
when the arm had changed the payload where it lies.

## Decision

**Enums in words.** An enum type whose payloads, at any depth, are numbers,
booleans, `None`, or records and tuples of them is a record of a tag and as many
words as its largest variant needs. Variants share words. It is that record in
locals, arguments, results, fields, list elements and in the payloads of
other enums. A payload that some place names, as a view of it does, keeps the
enum in a box, since the name says where in the box it lies. So does an enum
the runtime makes, other than `Lookup` and `iter.Step`.

**Their boxes.** A dictionary, a set and a type the runtime reads still hold a box. It
keeps the same bytes as the words, so one copy turns either into the other. A
variant without payloads, or with one small `int64`, is one shared box.

**Generic classes.** An instance of a generic class made with number types, whose
fields hold no box and no union, is the record a plain class with those fields
would be.

**Loans of numbers.** A shared loan of an element made of at most eight numbers
reads them once, where the loan begins. Nothing can change the element while the
loan lives. The index is checked there, as before.

**Union elements.** A local that only reads an element of a list of unions takes the
tag and the box the list keeps, with no reference of its own. Records and
numbers in the union are copied. A function that hands a part of it to an owner
keeps the copy.

**Write back.** The end of a `match mut` arm compares the arm's payload boxes with
those the variant holds. When each is the same, and nothing else holds the variant,
it stores the numbers and lets go of its references. Otherwise it builds the
variant as before.

**Receivers of a union.** When every member of a union takes a shared `self` in
a method, a call on the union lends the member.

## Consequences

- Bytes a variant does not use are zero, so equal values have equal words. An
  enum with a float in a word that another variant uses for something else is
  compared payload by payload.
- A generic function that no call reaches picks among every type of the program.
  It no longer decides which methods lend their receiver. A function that uses a
  trait object is not generic in this sense.
- A write back in place needs the variant in a local, a parameter or a field. In a
  loop such as `for column in mut columns`, the variant is still built again.
- A dictionary or set with such an enum as its key still makes a box for a variant with
  payloads.

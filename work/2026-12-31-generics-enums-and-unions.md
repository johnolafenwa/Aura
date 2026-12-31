# Numbers in generics, enums and unions

## Goal

The 200 feature tests of the Rust suite showed 15 tests from 14 to 199 times
slower than ordinary Rust, in four groups: numbers and records in generic code,
enum values built or changed in place, optional and union values, and heaps and
sorted sets of a class with its own `Ord`. Find the general causes and fix those.
No test program changed.

## Causes and changes

The design is in
[ADR-0443](../architecture_docs/decisions/0443-numbers-in-enums-and-generics-are-words.md).

- An enum of numbers, such as `Result[int64, Fault]` or `Shape.Circle(float64)`, was a
  box. It is now a tag and words wherever generated code keeps it: locals,
  arguments, results, fields, list elements and the payloads of other enums.
- An instance of a generic class at numbers was a box. It is now a record.
- A generic function followed a loan to the list for each use of an element. It
  now reads a number once.
- A generic body that nothing calls counted as a caller of every method it might pick,
  and so made those methods own their receivers.
- A list of `int64 | str` or `Book | Coffee` copied each text or object it read.
  A match now uses the one the list keeps.
- The end of a `match mut` arm built the variant again. It now leaves one that was
  changed where it lies.
- `insert`, `pop(i)` and `swap` of numbers, records and boxes went through values.
- A loop over a set of numbers made a box for each.

## What is left

- A sorted set of a class with its own `Ord` makes many small calls per insert.
- `for column in mut columns: match mut column` still builds the variant again.
- The first pass over a list of `int64 | str` puts each text into a box of its own.
- A dictionary or set keyed by an enum of numbers makes a box for a variant with
  payloads.

RESULTS

## Text for the changelog and the task board

This branch leaves `CHANGELOG.md` and `work/task-board.md` alone. For the pull request
that updates them:

> - Enums, unions and generic classes that hold only numbers and booleans no longer
>   use the heap in compiled programs. `try` with such an enum as its error,
>   lists of `int64 | None`, and generic pairs, trees and iterators are 5 to 70
>   times faster.
> - `match mut` on an enum in a variable or a field changes a list or a text in it
>   without building the enum again. Matching the elements of a list such as
>   `list[int64 | str]` copies nothing.
> - Heaps and sorted sets of a class with its own `Ord` are 6 to 25 times faster,
>   and a loop over a set of numbers about 9 times.
> - `values[0].clone()` on a list of unions compiles when the variable it is
>   stored in has no declared type.

> ## Numbers in generics, enums and unions (in review)
>
> - Target: generic code and enums, unions and optionals of numbers cost no box.
> - Done: ADR-0443 and the causes in the
>   [work note](2026-12-31-generics-enums-and-unions.md).
> - Remaining: CI on the third combined speed PR.

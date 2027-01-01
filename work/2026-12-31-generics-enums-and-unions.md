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

## Results

Milliseconds at the small size on an Intel machine with 4 processors. "Before" is
the second speed branch at ad463ba18. The last column compares the merged branch with
ordinary Rust at four times that size, best of three runs; tests ran beside it, so read
it as approximate.

| Feature test | Before | After | Times Rust |
| --- | ---: | ---: | ---: |
| `enum_list_payload_write` | 166 | 46.5 | 4.5 |
| `enum_state_machine` | 933 | 14.0 | 1.2 |
| `generic_largest` | 1,333 | 45.1 | 2.6 |
| `generic_pair` | 163 | 29.5 | 2.4 |
| `generic_result_wrapper` | 202 | 12.4 | 1.1 |
| `generic_tree_map` | 278 | 9.8 | 1.3 |
| `heap_of_objects` | 1,011 | 103 | 11.9 |
| `iterator_generic_sum` | 578 | 27.7 | 2.9 |
| `object_linked_by_index` | 1,081 | 12.4 | 1.0 |
| `optional_list` | 427 | 16.4 | 1.2 |
| `result_in_list` | 151 | 15.4 | 1.3 |
| `result_try_chain` | 1,419 | 10.3 | 1.0 |
| `sorted_set_window` | 1,814 | 274 | 34.2 |
| `union_number_or_text` | 197 | 110 | 9.4 |
| `union_of_objects` | 169 | 55 | 10.5 |

A heap of objects with a hand-written `Ord` and an enum field went from 627 to
26 ms, and a loop over a set of numbers from 343 to 38 ms.

The 68 older programs of the suite and all 200 feature tests print what they printed
before. None of the older programs is slower.

## A defect found on the way

The sweep over all run-pass fixtures showed a double release: a float changed through a
trait object in a `list[dyn Trait]`, in a `for item in mut items` loop, was given
to the list and released again. It needs a list where no method behind the trait
takes a box. Version 0.19.0 has it too. `store_native_element_call` now drops its
claim on the box on every path. `trait_object_float_mut_calls` covers it, because
its enum is now kept in words.

## Checks

On the branch merged with `claude/project-thread-daol3k` at f8b0e29f4:

- `aura-compiler` library tests, with the exception below; `aura-runtime` library
  tests (2,154); clippy for all targets of the three crates; `cargo fmt --check`;
  `scripts/test_aura_identity.py`.
- All 1,323 run-pass fixtures built natively, compared by output and exit code, and all
  282 run-fail fixtures, compared with `aura run` by error and position.

On the branch before that merge: about 470 programs (300 of them random) built and run
with a runtime that overwrites freed memory, compared with `aura run`; the checks with
`--cfg coverage` and for wasm32.

`package_io_helpers_cover_local_error_paths` cannot pass as root, so it did not run
to success here.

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
> - Heaps and sorted sets of a class with its own `Ord` are 6 to 24 times faster,
>   and a loop over a set of numbers about 9 times.
> - `values[0].clone()` on a list of unions compiles when the variable it is
>   stored in has no declared type.

> ## Numbers in generics, enums and unions (in review)
>
> - Target: generic code and enums, unions and optionals of numbers cost no box.
> - Done: ADR-0443 and the causes in the
>   [work note](2026-12-31-generics-enums-and-unions.md).
> - Remaining: CI on the third combined speed PR.

# Tuples, Sorting and Trait Calls

How generated code reads tuples of numbers and calls functions on list
elements without a copy. The decisions are
[ADR-0412](decisions/0412-tuples-of-numbers-are-records.md),
[ADR-0413](decisions/0413-calls-reach-elements-where-they-lie.md) and
[ADR-0414](decisions/0414-function-contracts-of-grown-containers.md).

## Which Tuples Are Records

| Tuple | Kept as |
| --- | --- |
| every element a number or a boolean | words, or bytes in its list or class |
| an element that is a copy class or tuple of those | the same, laid out flat |
| an element that is a `str`, list, class or union | a boxed tuple |
| a dict entry of numbers | the runtime tuple, read and written in place |

`plain_tuple` in `native_codegen_plain_tuples.rs` decides. The record's class
name is the text of the tuple type, which no class can have. `is_tuple` tells
the two apart where the runtime needs a value.

## Which Calls Use the Element in Place

| Call | Condition |
| --- | --- |
| `f(xs[i])`, and a sort's callback by name | `f` borrows the parameter |
| a lambda that captures values | it does not change what it captures |
| `shape.area()` on `list[dyn Shape]` | every candidate borrows `self` |
| `shape.move(1)` on `list[dyn Shape]` | every candidate is one of `receiver_keepers` |
| `rule.price(x)` with a `def` field | the arguments do not name `rule` |

`native_element_loans` picks the loans. A loan that misses, such as one of a
list whose elements are packed in place, goes through the runtime. The runtime
gives the list one box an element after a few misses.

## What Must Hold

- Two loans of one list in one call are both read-only.
- A callable value owns its arguments, so its call adds a reference. The MIR
  retain before that call is left out, or the count would be one too high.
- Element names in the validated contracts are merged from the outermost
  container in, since an outer name is part of the inner ones.

## Gaps Left

- Tuples that hold a `str` or a class are still boxed.
- A trait method that assigns to `self` as a whole uses the runtime walk for
  every class in the list.

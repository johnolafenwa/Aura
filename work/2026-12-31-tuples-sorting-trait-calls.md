# Tuples, sorting, trait calls and stored functions

## Goal

The Rust comparison suite found four general causes of slow programs: tuples
in lists and returns, sorting classes, trait methods on a list of several
classes, and calls of a `def` kept in a class. Fix each for every program. A
list of objects that hold functions also failed to build with AU2999 when a
loop grew it.

## Result

Medians in milliseconds at the suite's small sizes, from one session on a
shared four-core x86-64 Linux host. Aura 0.19.0 ran five times and the new
compiler seven. Outputs matched.

| Program | 0.19.0 | Now | Ordinary Rust | Expert Rust |
| --- | ---: | ---: | ---: | ---: |
| shape_scene | 610 | 11.6 | 5.9 | 2.8 |
| price_rules | 106 | 10.9 | 7.4 | 6.1 |
| order_sort | 124 | 44.4 | 10.1 | 4.7 |
| option_prices | 64 | 57.1 | 5.4 | 4.0 |
| endless_life | 317 | 208 | 13.7 | 2.5 |

The gain for `endless_life` comes from the dict work this branch builds on. At
the medium sizes the new compiler takes 1.96 times ordinary Rust on
`shape_scene`, 1.69 on `price_rules`, 8.3 on `order_sort` and 17 on
`option_prices`.

The small examples, one run each in milliseconds:

| Example | 0.19.0 | Now |
| --- | ---: | ---: |
| Read 1,000,000 tuples from a list | 173 | under 1 |
| Write 1,000,000 tuples to a list | 756 | under 1 |
| 1,000,000 passes of two trait calls on a mixed list | 601 | 6 |
| Sort 1,000,000 objects by key, in lists of 1,000 | 470 | 13 |
| Sort 400,000 objects that hold text, with `compare=` | 1,485 | 103 |
| 1,000,000 calls of a stored function | 47 | 2 |

## Causes and changes

- Every tuple was a box. A tuple of numbers now has the copy class layout
  ([ADR-0412](../architecture_docs/decisions/0412-tuples-of-numbers-are-records.md)).
- A sort copied its elements for each call of the callback, and trait calls
  and `def` fields went through the runtime. They now use the box the list or
  object keeps
  ([ADR-0413](../architecture_docs/decisions/0413-calls-reach-elements-where-they-lie.md)).
- Validation refused functions that a loop added to a list written with its
  first elements
  ([ADR-0414](../architecture_docs/decisions/0414-function-contracts-of-grown-containers.md)).

A sort key written as a lambda that captures nothing is now called by name. The
verifier reports a check that depends on its order as unknown. It reported it
as unsupported before. Either way the check stays open.

## Checks

- 3,485 of 3,491 compiler library tests passed in the full run. Four of the
  other six expected a tuple of numbers to be boxed, or the old verifier
  wording. They have new expectations and pass. One needs a user other than
  root. One runs every example within a time limit that a debug compiler on
  this host exceeds.
- Every run-pass fixture was built and run natively. All outputs matched.
  `scheduler_mixed_wakeups` failed once on the loaded host and then passed five
  times.
- The callable contract, freestanding, lambda, memory leak, native code and
  backend parity tests passed.
- After the last change, which lends the elements a derived `Ord` compares, the
  185 fixtures on sorting, ordering and traits ran again and passed.

## Remaining

- `option_prices` spends its time in `math.log`, `math.exp` and `math.cos`,
  each a call into the runtime.
- `endless_life` keeps tuples as set and dict keys, which are still boxed.
- `order_sort` boxes its `(str, int64)` sort keys. A sort of 500,000 objects by
  a derived `Ord` takes 1.5 s, about as long as in 0.19.0. Each comparison
  follows pointers to both objects and their text.

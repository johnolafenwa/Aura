# ADR-0416: A loop that writes elements keeps the lengths of a list and its rows

Status: Accepted.

## Context

The verifier makes every local that a loop writes unknown where the loop begins.
After `a[i][j] = v` in a loop it so knew neither how long `a` is nor how long any
row is, even with a `requires` that states both. Outside a loop, `a[i][j] = v` was
not modeled: it made every element and every row length unknown. Most bounds checks
of matrix code stayed open for these two reasons.

## Decision

- Each write of a loop is described by its place and by how many levels of list
  there keep their lengths:

  | Write | Keeps |
  | --- | --- |
  | `a = b`, `a.append(row)`, `f(a)` with a `mut` parameter | nothing |
  | `a[i] = row`, `a[i].append(v)`, `f(a[i])`, `a.swap(i, j)`, a sort | the length of `a` |
  | `a[i][j] = v`, `a[i].swap(j, k)` | the lengths of `a` and of its rows |

- A list keeps what all of its writes in the loop keep. Its elements are unknown, as
  before. The rule covers a list in a field, such as `self.rows[i][j] = v`.
- A write through a view counts as a write to what the view borrows.
- `a[i][j]` is one element of the row that `a[i]` names. A write to it changes that
  element and nothing else.
- `a.swap(i, j)` puts each of two elements in the place of the other. Before, the
  elements were unknown after it.
- A release build also leaves out a proved check of an element borrowed through a
  view of its row, which some forms of `a[i][j] = v` compile to.

## Soundness

- An unlisted operation keeps nothing. So does a write of a local that a closure
  captures, a write through a view that a function returned, and a view that moves
  along what it borrows.
- A write to a place that holds the list, such as `self = other` or
  `self.grid = grid`, keeps nothing of the list.
- A view that begins before a loop now still names what it borrows inside and after
  the loop. Without this, `row.pop()` after the loop would leave the kept length of
  the row in place.
- `verify_kept_lengths_tests.rs` holds programs that replace or resize a row in
  each of these ways. Each one really fails when it runs, and the test requires that
  the verifier leaves its check open.

## Consequences

- Elimination with row swaps verifies completely in half a second, with a
  `requires` and an `invariant` that every row has `n` elements.
- A row's length must still be stated once. A function that takes a
  `list[list[float64]]` without a contract cannot know that its rows are equal.
- All 276 verified programs of the book and manual prove as many checks as before.

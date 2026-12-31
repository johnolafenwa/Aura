# ADR-0419: A loop finds each row of a nested list once

Status: Accepted.

## Context

The inner loop of an elimination, `a[i][j] = a[i][j] - m * a[k][j]`, names two rows
that the loop never changes. Generated code found both rows in `a` again in every
pass, checked their form, bounds, and holders, and read the address and length of
their elements from memory. LLVM could not vectorize the loop. `lu_solve` of the Rust
comparison suite took 9.8 times as long as Rust for this reason. Bounds checks were a
small part of it.

A loop over flat lists had none of this cost: it reads each list's view once where it
is entered.

A read through a row view, `view row = a[i]` and then `row[j]`, was worse. Each read
copied the whole row.

## Decision

- Before an innermost loop, native code finds each row that the loop reaches at an
  index it does not change, such as `i`, `i - 1`, or `0`. A copy of the loop works on
  these rows as on flat lists. A row view that begins before the loop is such a row.
  The nested list may be a local, a parameter, or a field of an object that either
  holds, such as `self.rows` or `pair.left.rows`.
- The copy runs only when every row is ready where the loop is entered. The index is
  in range, and the row keeps its elements as scalars. For a row that the loop writes,
  nothing else shares the outer list, the row, or its elements. An object that holds
  the list must keep its fields in place, which it does while nothing shares it.
- Otherwise the loop runs as it was written. An index out of range stops the program
  at the same access after the same work, and a shared row is copied when it is first
  written.
- One read of an element's list through a view lends the list where it lies. It no
  longer copies the list.
- A row passed to a function that changes it, `scale(a[i], 2.0)`, stays in the outer
  list for the call when the function keeps the row's box. Before, the row was taken
  out for the call. The function's first write then found the row shared, and its loop
  did not use its fast copy.

This is a pass on native code's own copy of the MIR
(`native_codegen_row_loops.rs`). The MIR that the interpreter runs and the verifier
reads stays the same, and so does the way that nested lists are stored.

## Soundness

- A loop that writes a row names the outer list only to reach rows that the copy
  holds. A loop that names it in another way, or that may resize a row, has no copy.
- A list that a closure or a task captures, or that a loan of the whole list reaches,
  has no copy.
- A loop that assigns an object, calls a method on it, or writes a field of it that is
  not a scalar has no copy for the lists of that object. A write to a scalar field,
  such as `self.total`, changes one place in the object and moves no list. A field of what a view shows has none
  either. The loop may change the elements of another list of the object.
- A write to a ready row changes one element where it lies. No row moves, so the rows
  found before the loop stay the rows of the list.
- Two indexes may name the same row. Reads and writes then meet in memory, as in the
  loop as written. LLVM checks for this before it uses its vectorized loop.
- A function keeps the box of a list parameter when it only reads, writes, and resizes
  the list, or passes it to such a function. A function that assigns a new list to the
  parameter does not keep the box, and its row is taken out as before.
- The checker refuses a call that may name one row for a `mut` argument and for another
  argument, so such a function never gets the same row twice. `f(a[2], a[0])` is
  allowed, because the rows differ. Native code keeps a row in place only when every
  other argument comes from another list, so this call takes the row out as before.

## Consequences

- `lu_solve` takes 1.08 times as long as ordinary Rust. It was 9.8 times.
- A program with such a loop holds the loop twice. A loop of more than 256
  instructions or 8 rows has no copy.
- A test of `axpy(a[i], b, m)` takes 0.055 s. It was 0.52 s, and a flat list takes
  0.050 s.
- A test of matrix methods on `self.rows[i][j]` takes 0.059 s. It was 0.50 s.
- A test of `self.total += self.rows[i][j]` takes 0.07 s, about as long as with a local
  total (0.06 s). It was 0.17 s, and 0.63 s when the loop also changed the row.

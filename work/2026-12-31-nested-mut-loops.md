# Nested Loops That Change List Elements

The ML programs of the Rust comparison suite found that `for value in mut row`
inside `for row in mut rows` cost up to 800 ns an element. The same loop over
a flat list cost 1.4 ns.

## Causes and Fixes

**The length of the inner list.** The inner loop asks `row` for its length
before it starts. `row` is a loan of an element, and generated code follows
such a loan to its place only when it knows every use of it. `row.len()` on a
loan that may change the row was not one of them. So the row was not followed,
nor was any element inside it, and each read and write walked the path from
`rows` in the runtime. The row is now lent to the operation
(`held_operation` in `native_codegen_nested_reads.rs`). This also covers
`row.is_empty()`, `value in row`, `row[i] = x` and `row.swap(i, j)`.

**The first pass over a deep list.** A list moves its elements into boxes,
which loans can follow, after misses on an eighth of its length. In a list of
lists of lists every inner list paid for that on its own, and the rows it
missed took the runtime path for all their elements. A loan that may change
its element and begins in a loop now moves the list at its first miss and
looks again. The move also gives the lists on the path their room back, which
a read by the runtime had taken.

**Lists of number pairs.** A nested loop over `list[list[(int64, int64)]]` was
planned as if it walked a dict, where a tuple needs a box to be stored.

**Text.** An element of an inner `list[str]` is read and written through the
inner list, where it used to walk the path.

## Numbers

20,000 elements in all, nanoseconds an element, on one processor of a shared
machine. "Before" is 289f95c5a. The first pass includes the move into boxes.

TABLE

## What Is Left

- `for value in mut table["a"]`, a list in a dict, still takes about 330 ns an
  element. A dict keeps its lists as values without a box, so there is no
  place to follow. A function that takes the list as a `mut` parameter is
  fast.
- `shelf.items.len()` inside `for box in mut shelf.boxes` passes `aura check`
  and `aura run`, and `aura build` refuses it: "uses suspended parent loan".
  It did so before this work.

## Checks

- `nested_mut_loops`, a new fixture with thirteen kinds of nested loop, gives
  the same output in the interpreter and in a built program.
- 48 random programs with loops two to five lists deep give the same output
  in the interpreter and in a build whose runtime overwrites freed memory.

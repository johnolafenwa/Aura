# Programs That Check But Do Not Build

The large programs of the Rust comparison suite hit seven programs that
`aura check` accepted and `aura build` refused. One was fixed with the nested
objects work. This change fixes the other six, and the ones a new generator
found. The rules are in
[ADR-0417](../architecture_docs/decisions/0417-what-a-match-and-a-loop-hold.md),
the generator in
[ADR-0418](../architecture_docs/decisions/0418-generated-programs-must-build.md).

## What the Generator Found

- Two arguments of one call, one lent as `mut` and one read, from one list.
- A loop over a list made from an element, whose body uses the element.
- `match mut` on a list element, and the arms beside it that bind nothing.
- Views that end in only some branches, at every depth of nesting.
- An optional tested again after it was proved.
- A `Copy` field of a viewed list's element as an argument, which failed when
  the program ran.
- A view used only in a loop's header.
- Two parts of one viewed object in one call, and `match mut` on a field of a
  view.
- A bare `match` arm that changes the list element whose optional it matched.
- `return (parts[0].copy(), parts)`, and the same in a constructor, an enum
  variant, a list or a dictionary.
- `view whole = node`, then `view leaf = whole.leaf`, then a write to
  `node.other`.
- `add(parts[1], parts[1].copy())`, where the first parameter is `mut`.
- `view leaf = node.leaf`, then a loop, slice, `sum`, `max` or `sorted` over
  `node.leaf.xs` while `leaf` is in use.

## Known and Not Fixed

- `match whole.maybe:` with `case Leaf as leaf`, where one arm uses `whole`
  and the other writes a sibling field in the statement that last uses `leaf`.
  The build still holds all of `whole` there.
- `take(parts[0].copy(), parts)` with two owned parameters is refused by the
  checker, which reserves `parts` for the whole call. Name the copy first.

## Slow Builds of Nested Loops

A 12-line function with three nested loops over dictionary entries took about
30 seconds to build with a debug compiler. The compiler copies a loop for
while its lists qualify for the fast path, inner loops first, so each loop
around another doubled the copies: eight of the innermost body, which LLVM
grew to 148,000 lines. It now stops at four, and the build takes 12 seconds.

Of 90 benchmark programs, 88 build to the same loops as before.
`regex_match` runs 1.6% more instructions and `spreadsheet` 0.2%, and neither
takes measurably longer.

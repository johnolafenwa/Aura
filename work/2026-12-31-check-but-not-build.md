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

## Known and Not Fixed

LLVM's loop unswitching grows some small functions with three nested loops
over dictionary entries to 148,000 lines of IR, so a release build of a
12-line function takes about 25 seconds. The Codex speed branch has it too.
`aura build --dev` is not affected.

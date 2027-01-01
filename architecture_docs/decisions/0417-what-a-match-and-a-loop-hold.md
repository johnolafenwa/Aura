# ADR-0417: What a match arm and a loop hold

Status: Accepted.

## Context

`aura check` accepted programs that `aura build` refused, because the checker
and the lowering disagreed on how long a loan lasts:

- `match mut nodes[i].kind:` lends the element for the whole arm. The checker
  let the arm read the element again.
- `case T as name` over a union is a view of the member. The checker ended it
  with its last use, and the build with the arm.
- `for key, leaf in held.by.items():` walks a new list. The checker ended
  `held` at the header, and the build after the loop. In `for leaf in
  held.leaves:` the loop does read through `held`, and the checker let the
  body use what `held` borrows.
- `rows[0].cells[1]` and `rows[0].cells[0]` are disjoint for the checker. The
  build tracks one selector, so to it both are all of `rows[0].cells`.

## Decision

- A `match mut` arm that binds a payload of an element holds the matched place
  until the arm ends. Reading or writing it there, or its whole collection, is
  `AU3002`. Other fields of the element stay readable. An arm that binds
  nothing holds nothing.
- A union member view ends with its last use in both.
- A view that only makes the value a loop walks ends before the body. A view
  the loop walks through lasts for the loop, and the checker says so.
- Under a bare `match`, a Copy union member is read when the arm begins and
  holds nothing. A bare `match` on an element holds a non-Copy member until its
  last use.
- A value made from an element holds nothing of the element, so what follows
  in the same expression may move the list.
- A view that only leads to another view, or to a matched place, ends there.
  The second holds its own part of the object alone.
- A place reached through a mutable view stays usable beside a loan of another
  part of it. Parts of one viewed list lent in one call share one loan.
- An element inside another element is lent with its whole collection. The
  checker refuses what the build cannot separate.
- Mutable loans of a call's receiver and arguments begin after its later
  arguments are read, so `push(a[i].xs, a[0].n)` builds.

## Alternatives

- **Track every selector of a nested place.** It would accept more programs.
  Footprints name one selector today, and the validator, the lowering and the
  native code all read them. This can come later without breaking a program.
- **Refuse all of them in the checker.** Most are plainly valid.

## Consequences

The programs the checker newly refuses did not build before.
`crates/aura-compiler/tests/fixtures/run-pass/` and `check-fail/` hold one
program for each case.

# ADR-0445: Private methods know the objects in their fields

Status: Accepted.

## Context

The verifier proves each function alone. An object of a class with invariants
holds them where it crosses a function boundary, and so does each object
inside it. Private methods were left out of that rule for `self`: they may be
helpers that repair a broken object, so they assume nothing of it. As a
result, a private method that calls `self.counter.bump()` could not prove the
invariant of `self.counter`, and its author had to make it `public`.

`list.sort(compare=...)` and a sort through a user `Ord` lower to a merge sort
of positions in MIR. The verifier did not model the last step, so it forgot
the length of the list.

## Decision

**Private methods.** `verify_private` picks, for each private method, the
classes of the field objects that it passes to a function that assumes their
invariants. The method assumes the invariants of those objects, and of the
objects inside them, on entry. Each call proves them of the receiver, and a
`mut self` method proves them on return. The two sides ask one table, so
nothing is assumed that is not proved.

A private method that calls another one on its own receiver needs what that
one assumes, so the classes spread to callers until nothing changes. A class
is then dropped from a method when

- the method is reached in a way that proves nothing, found as for trait
  implementation methods (`verify_guard`);
- the method, or a function that calls it, writes inside an object of the
  class or of a class inside it; or
- a method that calls it on `self` does not know the invariant itself.

The last two only avoid new failures in programs that proved before. A private
method is visible in its own module only, and the table is made from that
module's functions, so every module that is verified gets the same one.

The invariant of `self` itself is still not assumed.

**Sorts.** `__permute` keeps the length and the elements, in an unknown order,
like a sort by keys. The index and overflow checks of the generated loops stay
in the report as run-time checks (ADR-0222). They hold for every comparator,
but nothing proves it yet. A build at level `contracts` passes. A function that
sorts through a comparator or a user `Ord` is not proved at level `strict`.

**Two older gaps.** A function used as a value, and a value that becomes a
trait object, now account for objects inside a parameter or the value, such as
`list[Account]`. Before, a program could break such an object and prove a
false `ensures`.

## Consequences

- A proof may move from a private method to its callers. After a loop, a caller
  may need an `invariant` about the object, as with a public method.
- A private method called from a trait implementation method of a class
  without invariants of its own assumes nothing.
- A program that passes a function taking a list of objects as a value has a
  check that is not proved. A correct program may have no way to prove it, so
  the check is runtime-checked and a build goes on at the level `contracts`.
  One such check keeps every check of the program, so a broken invariant
  still stops the run. Level `strict` refuses the build. To prove the
  invariants at each call through a value would lift this cost later.

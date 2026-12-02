# ADR-0210: The verifier models comprehensions, stepped slices, bit operations, and `Array` elements

Status: Accepted.

## Context

`aura verify` reported a check that read the elements a comprehension
builds, a stepped slice, `&`, `|`, or `^` of two values that are not
literals, or anything inside an `Array` as not modeled (`AU5104`,
ADR-0150). These are common in ordinary code, so contracts over them could
not be proved. The verifier must stay sound: a step it models must never
let it prove a check the program can break.

## Decision

**Comprehensions and loops that append.** A loop with one append on each
pass, which is what a comprehension with one `for` lowers to, records the
list and its length before the loop. After the loop, the verifier rewrites
the value appended on one pass as a term of the pass number: the loop
counter becomes a bound variable, a constant made before the loop stays,
a defined constant is inlined, and a constant made during the pass becomes
a function of the pass number with its facts quantified over it. A
constant the loop havocs ends the rewrite and keeps the elements not
modeled. With an append on every pass, element `k` of the new part is the
value of pass `k`. With an `if` filter, two functions are introduced: the
pass each element came from, increasing, and the slot of each pass that
was taken. The facts state that the element is that pass's value and that
every taken pass has a slot. A term over 20,000 characters, or a nested
comprehension, stays not modeled. `sum` stays not modeled.

**Stepped slices.** `xs[a:b:k]` checks that `k` is not zero, and gives the
length by the run time's formula, with `div` for both signs of the step.
The elements are a shifted store for step 1, a reversed store for step -1,
and otherwise a quantified copy: element `i` is element `origin + i * k`.
Stepped slices of `str` give their length.

**Bit operations.** `&`, `|`, and `^` of two values that are not literals
up to 64 bits wide are encoded exactly as the bit-vector operation on the
two's-complement words, converted back to an integer. A chain of bit
operations stays in bit vectors, and `~` of one is `bvnot`, so the solver
does not convert back and forth. Each word has the fact that converting it
back gives the value when the value is in range. `&` keeps its sign
bounds, and `|` and `^` get `a + b - (a & b)` and `a + b - 2 (a & b)`, so
linear reasoning needs no bit vectors. `int128` and `uint128` stay
bounded only.

**List equality.** `==` of two lists of integers, `bool`, or `str` is
equal lengths and equal elements at every index.

**`Array`.** An `Array` value is a record of its length, its shape, and an
items store indexed in row-major order. `zeros`, `full`, and `from_list`
check that the rank is at least one, no dimension is negative, the
element count fits an `int64` (for a literal rank up to four; otherwise
the check is not modeled), and for `from_list` that the count equals the
list's length. These checks were runtime traps the verifier did not see.
Reads and writes go to the row-major position. `clone`, `flatten`,
`reshape`, and a slice along the first axis keep the items. `+`, `-`, `*`,
and `/` check that the shapes broadcast, the overflow of each integer
element (pointwise for equal shapes), and a float divisor of zero, and
give each element where the shapes are equal. `transpose`, `matmul`,
`dot`, comparisons, and elementwise functions give the result's shape and
leave the elements not modeled.

## Consequences

- Contracts such as `forall(i in range(len(xs)), result[i] == 2 * xs[i])`
  over a comprehension, or over a loop that appends, prove without a loop
  invariant.
- A wrong claim about one of these now fails with a counterexample
  instead of being reported as not modeled.
- An `Array` constructor with a bad shape is now a failed check.
- Element facts are added lazily, only when a check reaches the list, so
  programs that do not use them pay no solver time.
- Not modeled yet: `sum`, nested comprehensions, `int128` bit operations,
  the elements of `transpose`, `matmul`, and elementwise functions, slices
  along later axes, tensor elements, escaping closures, and generators.

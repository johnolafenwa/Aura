# ADR-0235: The verifier models running totals, dict values, `match` in contracts, local function contracts, and closures passed as contracted callables

Status: Accepted.

## Context

ADR-0210 left several common forms reported as not modeled (`AU5104`):
`sum` and loops that add to a total, dict values that are objects or
lists, a contract about the payload of a `Result`, a local `def` with its
own contract, and a lambda or local function passed where a callable type
with a contract is expected. Each kept ordinary contracts from proving.
The verifier must stay sound: a step it models must never let it prove a
check the program can break.

## Decision

**Running totals.** A loop that writes an `int64` local only by adding to
it, at most once a pass, records the local before the loop. After one
pass the verifier introduces a function `partial(k)`: the total after `k`
passes, with `partial(start)` the value before the loop and the value
after the loop `partial(count)`. For the first 16 passes it states the
recurrence `partial(k + 1) = partial(k) + step(k)` exactly, so a short
list proves an exact sum. For any number of passes it states bounds: the
least and the most any pass adds, each the value of some pass, bound the
total by a product with the count. For each integer literal `c` the path
facts mention, up to 8, the same bound is also stated with `c` in place of
the product, over the least and most step, so no fact repeats the step
term. `sum` lowers to such a loop and gets the same facts. The facts give
bounds only, so a check of a total that a compiler-written loop keeps, as
for `sum`, stays not modeled (`AU5104`) when they do not prove it. A loop
the program writes keeps the failures it had, since its total was never
tagged as not modeled. `sum` of a literal list, whose counter has no
bound the executor tracks, stays not modeled.

The facts are quantified, which can keep the solver from writing down a
counterexample. A check that reaches them is first asked with them under
a 500 ms limit, then without them as before. A function stops making such
tries after three that do not prove their check. The facts are lazy, so
programs that do not read a total pay no solver time.

**Dict values.** A dict whose values are objects or lists keeps them in a
list store indexed by the key's index: the key itself for an integer key,
and `key_index(k)` for a `str` key, with quantifier-free facts that two
keys the function names have the same index exactly when they are equal.
Reads, writes, `get`, `remove`, `clear`, `values`, and `items` use it,
and a dict parameter's values carry their class invariant.

**`match` and `is_ok` in contracts.** A contract may use a `match`
expression and the `is_ok()` and `is_err()` methods of a `Result`. The
match is an if-then-else over the arms. Each arm's pattern is a test of
the variant, tuple, or literal, and its bindings name the payload. An
arm's value is defined only where its pattern matches.

**Local function contracts.** A local `def` may state `requires` and
`ensures` before its body. `old(...)`, `example`, and `decreases` are
rejected there. The body is proved against its contract, a run checks it,
and a call proves the `requires` and assumes the `ensures`, so a
recursive local function proves through its own contract.

**Closures passed as contracted callables.** A lambda or local function
made in the function being verified, passed where a callable type with a
contract is expected, is checked against that contract once: the
verifier runs its body on fresh arguments that meet the type's
`requires`, with the values it captured, and proves the type's `ensures`
of the result. Every capture must be by value and never changed. Any
other function value still reports `AU5104`.

## Consequences

- `sum(xs)` and `t += x` loops prove bounds from per-item facts, and
  exact sums of short lists.
- A wrong claim about one of these fails with a counterexample instead of
  being reported as not modeled.
- Not modeled yet: nested comprehensions, `sum` of a literal list,
  changes to a dict value through a borrow such as `d[k].append(x)`, and
  closures that capture by reference.

## Related

Builds on ADR-0150 (not-modeled reporting) and ADR-0210.

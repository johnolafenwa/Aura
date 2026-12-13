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
list proves an exact sum. For any number of passes it states bounds: for
each integer literal `c` the path facts mention, up to 8, if every pass
adds at least `c` (or at most `c`) then the total is at least (or at most)
`before + c * count`, and the least and most step of any pass bound it the
same way. The facts are lazy, so programs that do not read a total pay no
solver time. `sum` lowers to such a loop and gets the same facts. A loop
with no bound on the number of passes still proves nothing about
overflow, so `sum` over an unbounded list fails its overflow check with a
counterexample. `sum` of a literal list, whose counter has no bound the
executor tracks, stays not modeled.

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

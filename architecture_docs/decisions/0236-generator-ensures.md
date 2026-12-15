# ADR-0236: A generator's `ensures` describes each item it yields

Status: Accepted.

## Context

A generator function returns before its body runs, so an `ensures`
clause about its returned value had no meaning and the checker rejected
it. A loop over a generator therefore knew nothing about the items it
received beyond their type, and contracts over such loops could not be
proved.

## Decision

An `ensures` clause on a generator function states a fact about every
item it yields. `result` names the item, and the clause may read the
parameters, as the call passed them. `old(...)` is rejected, and so is a
parameter named `result`.

The checker rewrites each `yield value` to hold the value in a local,
check each clause on it with the parameters' entry values, and then yield
it. A run therefore traps with `` `ensures` clause failed `` at the first
item that breaks a clause, and the verifier proves each check as it
proves any `ensures`. The generator's wrapper does not check its clauses
on the returned generator.

A caller tracks which local holds the generator that a call made, with
the call's argument values, through plain copies and moves. Any other
write forgets it, and a merge keeps only what every path agrees on. In a
loop, a local that is only stepped with `next` keeps its generator. Each
`Step.Item` that `next` returns from a tracked generator has the clauses,
so a `for` loop over `countdown(n)` assumes them for each item.

## Consequences

- `for x in gen(...)` proves facts about `x` that the generator promises.
- A generator that may yield a value outside its clause fails at the
  `yield` with a counterexample, and traps at run time.
- A local that may hold another generator, such as after a reassignment
  on one path, gives the loop no facts.

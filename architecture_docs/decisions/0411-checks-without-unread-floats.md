# ADR-0411: A check is asked only about the floats it reads

Status: Accepted.

## Context

The verifier names each computed float with a constant and a fact that defines
it. Z3 got every definition with every check. For a check that is not true, Z3
must find a model of all of them, and a model of nested float divisions takes it
longer than the time limit. In three nested loops over a `list[list[float64]]`,
each bounds check used up more than a second and ended undecided. The function
took 7.5 s to verify.

## Decision

- The definition of a float constant, an array of floats or a condition on floats
  is a lazy fact (see `Exec::lazy_fact`). A check gets it only when the check
  reaches the constant.
- The definition is found from the constant and never from its operands. An index
  that a float was read at does not bring in the float.
- The weaker problem for float `/` and `sqrt` gets each reached definition as its
  axioms, as before.
- The check that a contract can hold gets every definition known at entry.
- When both ways of a branch on a float meet again, the path condition is the one from before
  the branch. Before, it named the tested condition, and so its floats.
- A counterexample leaves out a branch whose condition reads a float that the
  check was not told about, because the model says nothing about it.

## Soundness

Leaving out a fact can only make a check harder to prove. It cannot prove a false
check. A definition says nothing but what its own constant is, and one value always
meets it, so a model without it extends to a model with it. A counterexample
therefore stays one.

## Consequences

- The nested loops verify in 0.1 s. Their open checks now fail with a
  counterexample in place of ending undecided.
- All 276 verified programs of the book and manual prove as many checks as before.
- A check that is about floats is as slow as it was.

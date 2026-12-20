# ADR-0265: Class Invariants At Shared Value Boundaries

Status: Accepted.

## Context

An assertion about a shared value may cease to hold when a task releases
a lock. A queue consumer cannot assume which task produced its item.
Every writer can, however, establish the same predicate.

## Decision

Put the invariant on the payload class. Field refinements contribute clauses
as in ADR-0229. Check the class invariant before publishing a value in a
mutex, including initialization, replacement and every normal lock exit.
A trap while holding the lock poisons the mutex. An acquire gets a fresh
value satisfying the class invariant. It inherits no fact from a prior
acquire.

Check the element class invariant before each queue send attempt. Check
the default argument of `get_or` too, since it can become the result.
An item or ready outcome receives the element invariant only on its
success path. A failed receive provides no fact about an element.

Use the same hidden method as class construction. Keep it at run time,
including when an erased generic body must dispatch by the value's class.
The verifier uses the ordinary class invariant obligations at concrete
calls. Neither nested container contents nor synchronization order can be
inferred from the top-level predicate.

## Consequences

A temporarily invalid object can be repaired while the lock is held.
Publishing it in that state fails the ordinary class invariant check.
There is no new syntax or diagnostic family. Named tasks retain their
existing call contract. Starting one checks its preconditions and only
successful completion exposes its postconditions.

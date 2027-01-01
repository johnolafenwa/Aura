# Lost Changes After an Early Exit in `match mut`

An arm of `match mut` changes copies of the payloads and stores them in the
scrutinee when it ends. Changes could be lost without an error, in `aura run`
and in built programs, in every release from 0.9.0 to 0.19.0:

```aura
match mut expr:
    case Expr.Sum(sides):
        try rename(sides.left)
        try rename(sides.right)    # this change was lost
```

## Cause

`try`, `return`, `break` and `continue` store the arm before they leave it.
The compiler also turns off an arm's last store when the program assigns the
scrutinee itself, since the new value then replaces the payloads. It took the
early store for such an assignment. When the program stayed in the arm, every
later change was lost. That happened after:

- a `try` that succeeded;
- `and` or `or` outside a condition, such as `both = a and b`;
- `break` or `continue` of a loop inside the arm.

An assignment to the scrutinee of an outer `match mut` from inside a nested
one had the opposite fault. Only the innermost arm noticed it, so the outer
arm stored its old payloads over the new value.

## Change

- `mir.rs`: an early store no longer turns off later ones. An assignment turns
  off every open arm whose scrutinee it writes.
- `try` stores the arms only when it propagates an error. `break` and
  `continue` store only the arms they leave. So staying in an arm copies no
  payload, which also keeps recursive changes of a tree from copying it.
- An exit that ran a manager's `__exit__` could store an arm twice, the second
  time through a loan that had ended. The build refused such programs.
- An arm that binds nothing, such as `case _:`, stores nothing. The build
  refused some programs that stored it.
- `mir_ownership.rs`: a `try` that propagates an error uses the `mut`
  parameters, as `return` does. Built programs released one too early in two
  cases, and the caller then held nothing: a `try` that failed while a lock was
  held, and `state = try read()` that failed, with `state` a `mut` parameter.

## Why the tests missed it

The fixtures for early exits check that a change made before the exit
arrives. None changed a payload again after an exit that was not taken.

## Checks

A generator writes programs with nested `match mut` arms, loops, managers,
locks, `try`, and calls that change payloads, and runs the same steps in a
Python model. Before the change all 29 programs tried printed a wrong value.

## Known limits

An early exit from `for item in mut items`, where `items` is a payload of an
open `match mut` arm, is still refused: the loop holds the list that the exit
must store.

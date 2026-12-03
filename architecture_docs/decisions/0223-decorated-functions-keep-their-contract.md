# ADR-0223: Decorated functions keep their contract

Status: Accepted.

## Context

ADR-0053 rewrote a decorated function `run` into a private body
`__aura_undecorated_run` and a module constant `run` holding what the
decorators return. A call of `run` was a call through a function value, so
the verifier proved none of its `requires` and assumed none of its
`ensures` (`AU5104` at every call). Phase 1 of the proof-driven plan
(ADR-0220, ADR-0221) asks that no contract go silently unused: a contract a
reader wrote above a function must bind its callers.

## Decision

The name `run` is now a function with the declared signature, contract
clauses, decorators (for hover and `aura doc`) and docstring. Its body is
`return __aura_decorated_slot_run(args...)`, a private constant that holds
what the decorators returned. Decorated methods already had such an entry
point; they now keep their contract the same way.

- **Callers** prove `run`'s `requires` and assume its `ensures`.
- **At run time** the wrapper checks `requires` before the decorators run
  and `ensures` after they return, so the contract holds for the decorated
  function as a whole. A decorator that breaks the `ensures` stops the run
  there instead of handing the caller a value the contract forbids.
- **`aura verify`** marks the wrapper `@trusted` (it cannot see through the
  decorators), proves the body against the same clauses and reports it as
  `run (body)`, and reports the constant's call into the body as
  `run (decorators)`: its `requires` stays an `AU5104` run-time check,
  since a decorator may call the body with any argument.
- A proof status marker the reader wrote (`@verified`, `@trusted`) applies
  to the body.
- A decorator expression that names the function it decorates reads the
  slot, which is not yet initialized, and still reports `AU2001` naming the
  function.

## Consequences

- A program whose decorator returns values outside the declared `ensures`
  now stops with `AU4009`. Per ADR-0057 there is no compatibility mode; the
  contract was always meant to describe the decorated function.
- The `requires` is checked twice at run time (wrapper and body).
- The decorated name is a function, not a module constant, so it can be
  called from a module constant declared above it, and passing it where a
  `Callable` is expected takes an explicit constructor such as
  `Tool[A, R](name)`, as for any named function. The book's tool dispatch
  example does so.

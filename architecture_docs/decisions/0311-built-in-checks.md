# ADR-0311: Built-in checks are not written checks

Status: Accepted.

## Context

The `contracts` level refuses to run a program when a check the program wrote
is not proved. Implicit checks, such as an index, stay in the program and
stop a run that breaks them (ADR-0224).

Some checks the compiler adds used the same MIR form as a written `assert`:

- `min` or `max` of an empty collection
- the second test of an owned pattern's tag, before it takes the payload

So `max(xs)` stopped `aura run` where `xs[0]` did not. The `requires` of a
decorated function had the same result: the step that gives the body to its
decorators cannot prove it, although the body checks it in every run.

An error inside a loop that the compiler adds, as for `xs.map(f)`, was
reported at the line of whichever block was visited before it.

## Decision

- `AssertKind::Builtin` marks the two compiler checks. At run time it is an
  `assert`: the same code, `AU4001`, and the same message.
- Their obligations have the kind `built-in`, which is not a written check.
  One that is not proved makes the function runtime-checked.
- The verifier reads the payload of an enum value again when an owned pattern
  tests it a second time, so that check is proved.
- The `requires` a decorated function's body needs from its decorators is
  runtime-checked, in the function reported as `name (decorators)`. The
  class invariants of its parameters stay failed, because no run checks them
  there. A function that the program itself passes as a value also stays
  failed.
- Each path keeps its last source position, and a block that names none
  goes on from it.

`strict` still needs every check proved.

## Alternatives

- **Recognize the compiler's checks by their message.** A program can write an
  `assert` with the same message.

## Consequences

A new check that the compiler adds with `AssertFail` must choose between
`Assert` and `Builtin`.

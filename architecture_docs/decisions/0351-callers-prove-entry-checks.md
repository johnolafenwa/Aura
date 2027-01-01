# ADR-0351: Proved calls remove a function's entry checks

Status: Accepted.

## Context

A function checks its `requires` when it starts. A public `mut self` method
also checks its class invariant. The function's own proof assumes both, so
it cannot show that they hold. ADR-0306 kept them in every build, because a
caller the verifier does not see may break them. They were most of the cost
that ADR-0350 left behind: a method with a `forall` invariant still read the
whole list at each call.

## Decision

A build leaves out the entry checks of a function when it can show that
nothing else runs it. Every mention of the function in the MIR of the whole
program must be a direct call whose `requires` and class invariant are
proved.

- Mentions are counted in the serialized MIR, not in what the verifier
  walked. A use the verifier does not know keeps the checks. So do a
  function value, a task, a call from a `@trusted` body and a call from code
  the verifier does not model.
- Some functions can start without a mention: `main`, `close`, names with
  double underscores, trait methods and `export "C"` functions. They keep
  their checks.
- Functions of the program's source modules are looked at, as for every other
  removal (ADR-0342). The standard library keeps its checks.
- The checks stay when an erased check anywhere in the program is open, as
  in ADR-0306.

The argument is by induction over the calls of a run. The first call that
broke a `requires` would come from a caller whose own entry checks held. The
proof covers that caller, so the call cannot exist.

A `@trusted` function follows the same rule. Its `requires` is about its
callers, and its trusted body plays no part in their proof. Its `ensures`
is not proved and stays.

## Consequences

- One unproved use of a function keeps its entry checks for all its callers.
- A `requires` that is removed no longer stops a debugger or a C library
  that calls the function in some way the compiler does not know. Only
  `export "C"` functions are meant to be called from outside, and they keep
  their checks.

## Alternatives

- **Two copies of each function.** One copy checks and one does not. Proved
  calls would always be free, at the price of a larger binary. This can
  follow if programs with mixed callers turn out to matter.
- **Trust the walk to list the callers.** A call the walk misses would lose
  its check without a proof.

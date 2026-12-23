# ADR-0310: A wait checks its duration, not the constructor

Status: Accepted.

## Context

`aura verify` proved a range at `Duration.ms`, `Duration.seconds` and
`Duration.minutes`: the amount was not negative, and it fit an `int64` count
of milliseconds. The runtime has no such rule. A `Duration` is an `i128` of
nanoseconds, any `int64` amount fits, and a negative one is a valid value. So
`Duration.ms(-5)` was reported as unproved in programs that never stop.

The runtime does stop when a program waits for a negative duration. The check
at the constructor was the only one that could catch that, and it missed a
wait whose duration came from a parameter or from arithmetic.

`control.retry` failed for a similar reason. Its expansion counts attempts,
and the verifier could not prove that `attempt + 1` fits.

## Decision

- The verifier models a `Duration` as its integer count of nanoseconds. The
  constructors, comparisons, `+`, `-`, `*` and `//` are exact, in code and in
  contracts.
- The constructors have no check.
- `sleep`, each `Duration` source of `select`, and the timeout of
  `wait_any`, `wait_all` and the `Queue` and `Task` methods prove that the
  wait is from 0 to `i64::MAX` nanoseconds, about 292 years. Every host timer
  holds that much.
- Arithmetic proves that a divisor is not zero and that the result fits an
  `i128`. A proved one is not a site for check removal, because the runtime
  function that computes the result makes the check itself.
- A call of `control.retry` proves that `max_attempts` is at least 1 and that
  `initial_backoff` is a valid wait. The expansion tests
  `attempt >= max_attempts`, so the next attempt cannot overflow. Its own
  sleep has no check: the backoff doubles only after the program slept for it,
  so it leaves the range only after 146 years asleep.
- These wait checks are preconditions of a library call. One that is not
  proved makes the function runtime-checked. `strict` refuses it.
- Network, file and process timeouts have no check. Those calls return an
  error for a bad timeout.

## Alternatives

- **Drop the constructor check and add nothing.** `sleep(Duration.ms(-5))`
  would be reported as proved and then stop the program.
- **Make a negative wait return at once.** This changes the language, and a
  negative wait is most often a mistake.

## Consequences

A function that passes a `Duration` parameter to `sleep` needs a `requires`
on it at `strict`.

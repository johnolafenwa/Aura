# ADR-0362: `tensor.start` runs work without waiting for it

Status: Accepted.

## Context

`eval` and `to_array` wait for the GPU. An engine that reads the ids of a
step before it prepares the next one leaves the GPU idle for the whole time
the CPU spends in between, which for a small model is as long as the step.

## Decision

- `tensor.start(tensors)` hands their work to the device and returns. For
  small results it also queues a copy to host memory and an event after it.
- Reading a started tensor waits for its own event, and not for work started
  after it. So a program can start step two, then read step one.
- Small inputs of a step travel to the device in blocks that both sides can
  reach, without waiting for earlier work.
- On the CPU device the work is done when `start` returns.
  [ADR-0377](0377-metal-timeline.md) covers Metal.

## Consequences

- A step can use the result of the step before it as a tensor, before the
  program has read it.
- A device failure is reported when a result is read.

Completion: the started work tests in `tensor_paged_tests.rs`, and the
engine's `begin` and `finish`.

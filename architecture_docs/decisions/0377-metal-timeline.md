# ADR-0377: Metal kernels start without waiting

Status: Accepted.

## Context

[ADR-0362](0362-started-work.md) lets a program prepare a step while the GPU
runs the last one. On a Mac the CPU and the GPU share memory, so no copy is
needed, but a read must know when the GPU is done.

## Decision

- The kernels of a plan go to one queue in command buffers, each with a
  number. A buffer carries the number of the last command buffer that uses
  it, and a read of a tensor waits for that number.
- A first command buffer of 48 kernels starts while the rest are listed.
- Kernels of one command buffer run at once. A barrier goes only before a
  kernel that touches memory an earlier one writes, or writes memory an
  earlier one reads.
- A dropped buffer waits in the pool with its number. A kernel may write it at
  once, because the queue keeps the order. The CPU takes only buffers whose
  number has passed.
- A cache is written in place when nothing outside the run holds it.
  Otherwise the GPU copies it first.

## Consequences

- A failed kernel is reported by the next read of any later tensor.
- At most 64 command buffers are under way. A program that starts more waits
  for the oldest.

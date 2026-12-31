# ADR-0375: `PackedTensor` is a type of its own

Status: Accepted.

## Context

A packed matrix cannot be added, sliced or indexed. If it were a
`Tensor[q4]`, most members of `Tensor` would fail when called.

## Decision

- `tensor.PackedTensor` has the members a packed matrix can have:
  `linear(x)`, `rows(indices, like)`, `to_float32()`, `shape()`, `format()`,
  `device()`, `to(device)` and `clone()`.
- Its shape is `[outputs, inputs]`, as in the file and in PyTorch, while
  `tensor.linear` takes `[in, out]`.
- `linear` states in its contract that the last axis of `x` is `inputs`, so
  `aura verify` can find a wrong layer.
- `pack(matrix, format)` rounds a float matrix to `q8_0` or `q4_0`. The
  `_k` formats need a search for good scales, and files already have them.

## Consequences

- A model written for float and packed weights needs a field for each, or two
  model classes.

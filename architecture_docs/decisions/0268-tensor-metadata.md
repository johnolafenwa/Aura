# 0268. Tensor Metadata in Contracts

## Decision

Use the same read-only methods in ordinary code and in contracts.
`x.dtype()` returns the name of the type argument of a concrete tensor.
`x.device().name()` reads the device and `x.device().is_gpu()` tests
whether it is a GPU. A refinement can use these methods wherever a
`requires` or `ensures` clause can use them.

The element type belongs to the tensor signature. In particular,
`Tensor[float16]` has dtype `"float16"` even when its host array holds
`float32` values. Give each concrete type its own implementation of the
read so execution and verification use the same rule.

## Consequences

This needs no new literals or parser productions. A type such as
`Tensor[float32, (M, N)]` keeps its existing shape contract. Device
constraints are independent of axis constraints. A misspelled name is
a different string. Conflicting preconditions can make a function
unreachable.

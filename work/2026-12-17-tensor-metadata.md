# Tensor Metadata Contracts

## Goal

Prove tensor dtype and device facts together with shape constraints.
Check device compatibility at arithmetic calls and preserve element
checks the verifier cannot decide.

## Changes

- Concrete tensors expose `dtype()`. Contracts and refinements also read
  `device()`, `name()` and `is_gpu()`.
- The shape model carries device values through constructors, arithmetic,
  reductions, views, transfers and casts. An optional GPU lookup
  identifies the device on its successful branch.
- Matrix multiplication and elementwise operations check that inputs
  share a device. Tensor construction, transfer and conversion check the
  Metal restriction on `float64`. Numeric scalar compatibility follows
  the runtime's integer bounds.
- The example and fixtures cover shape types, dtype changes, device
  constraints and a device refinement.

## Verification

Four initial regression tests failed before the change. The 24 recovery
tests and the 22 tests selected by `cargo test -p aura-compiler --lib tensor`
passed. They cover both successful proofs and checks that must stay
open. The positive fixture runs on the CPU. Formatting and the 12 Aura
identity tests passed.

## Limits

Availability of a GPU and the choice of default device are runtime facts.
Numeric casts that depend on individual elements retain runtime checks.
Calls outside the shape model do not infer a device from the arguments.
The type checker already rejects mixed tensor dtypes at typed binary calls.

# ADR-0230: Tensor shape types are contracts about `shape()`

Status: Accepted.

## Context

Shape mismatches are the most common bug in tensor code, and Aura found
them only at run time (`AU4007` inside the operation that failed). The
proof-driven plan (phase 3) asks for symbolic shapes in the type:
`Tensor[float32, (B, T, C)]`. The verifier already models every tensor's
shape as a rank and a list of sizes (`verify_recovery.rs`), and contracts
may call `shape()` and `len()` on a tensor (sema allows both because a
tensor never changes). So a shape can be a contract, with no new type
system feature and no change to what a `Tensor[E]` value is.

## Decision

- The parser reads a second argument of `Tensor` that starts with `(` as
  a shape: axes separated by commas, each a size (an integer literal), a
  name, or `_`. Any other axis is `AU2162`.
- A shape is allowed only as the outermost type of a parameter or result
  of a function, method or trait method. Anywhere else (inside another
  type, in a union, on a field, a local or an alias) it is `AU2161`. A
  local function rejects it like a refinement.
- The parser takes the shape off the type, which stays `Tensor[E]`, and
  adds one clause per shaped value: a `requires` for a parameter, an
  `ensures` for the result. The clause is
  `len(v.shape()) == rank` and, for each axis `i`:
  - a size `k`: `v.shape()[i] == k`;
  - a name that is a parameter of the function: `v.shape()[i] == name`;
  - another name seen before: `v.shape()[i] ==` the axis where it was
    first seen, in signature order (parameters, then the result);
  - another name seen first here: nothing; it names this axis;
  - `_`: nothing.
- The clauses come before the refinements and the written clauses, so a
  shape clause failing reports first, with the generated text.

## Consequences

- Shapes are checked at run time like any contract (`AU4009`) and proved
  by `aura verify` at each call; the built-in engine settles the integer
  equalities without the solver.
- Shape names are not type parameters: they cannot be named in the body.
  Write `x.shape()[0]`, or make the size a parameter and name it in the
  shape.
- Not done yet: shapes on fields, locals and aliases, shapes inside other
  types, and arithmetic in axes (`2 * C`).

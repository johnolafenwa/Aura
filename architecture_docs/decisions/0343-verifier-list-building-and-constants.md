# ADR-0343: The verifier reads module constants and models list building

Status: Accepted.

## Context

`extend`, `xs + ys`, `[x] * n` and module constants were outside the modeled
subset. Table-driven code uses all of them. Contracts could name a module
constant at run time, but the verifier reported the clause as not
modeled.

## Decision

- `xs.extend(ys)` gives a list of both lengths added. A position below the old
  length reads the old element, and any other reads `ys` from its start.
  `xs + ys` lowers to it.
- `[x] * n` with a copied element type lowers to a loop of appends, so the
  verifier sees a loop it already knows and native code builds no temporary
  list.
- A module constant frozen at build time (an integer or `bool`) is its value,
  in code and in contracts. A frozen list of integers is a list with those
  elements, in code only.
- A constant whose name is also a parameter or local anywhere in the program
  is not modeled in contracts. The clause then reports the name as not
  modeled. This can refuse a correct proof, and it can never read a hidden
  name as the constant.
- An imported module's own `from` imports of constants are part of its
  namespace (`ModuleNamespace.imported_constants`). Lowering uses them too,
  which fixes a crash.

## Consequences

- `const LIMIT: int64 = 1 << 20` can be used in a contract without repeating
  the number.
- Constant lists of other element types are still not modeled.

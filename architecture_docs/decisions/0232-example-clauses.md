# ADR-0232: Example clauses

Status: Accepted.

## Context

A contract can be internally consistent and still wrong about what the
function is for. A concrete example is the quickest check a reader or an
agent can write. Checkpoint 70 asks for examples checked by the prover and
run by `aura test`.

## Decision

`example condition` is a contract-position clause of a module-level function or method.
The parser turns it into a hidden function `__aura_example_<n>_<name>` that
binds the condition to a `bool` and asserts it with a message starting
`` `example`: ``. Sema checks it as ordinary code.

The verifier treats the branch into that assertion's failure specially: it
asks whether the contracts of the calls rule the example out (a query for
`not condition`), and the outcome is inverted. A proof is a contradiction,
AU5174 with fix `fix-example`. A model means the example can hold. An
unknown or unmodeled answer stays open. A second solver does not cross-check
an example, since its proof is a model. The walk continues with the example
assumed, and each call still proves its callee's `requires`.

`aura test` runs each example function as a test case. With no inputs it
also runs the examples of the package's `src/` modules.

## Consequences

- An example agrees with the contract, not with the body: the body is
  checked by running it in `aura test`.
- Examples are reported as `name (example)` and do not count as functions.
- A body whose first statement calls a function named `example` with an
  argument is read as an example clause, as `requires (x)` would be.

# Generated Contract Tests

Exercise the contracts that callers rely on, including trusted bodies.
The runner verifies the original module first, then runs calls through
the MIR test runner. It reports skips and failures with the input values.
See [checkpoint 83](../architecture_docs/83-contract-tests-design-checkpoint.md)
for the supported signatures and the temporary file requirement.

## Verification

The initial six CLI tests failed on the unknown flag. They pass with
the flag in place, including trusted postconditions, nested preconditions,
stubs, package discovery, invalid limits and a sparse precondition.
The three input tests pass with pinned Z3. On the example below, 32 calls
to `clamp` and 14 calls to `midpoint` passed. The runner rejected 12 and
114 inputs respectively.

```sh
cargo test -p aura --test contract_tests --test contract_inputs
aura test --contracts --seed 42 --cases 32 examples/tooling/contract_examples.au
```

## Follow-Up

Check the platform matrix in CI. Supporting receiver construction and
user-defined types needs a way to supply values of those types.

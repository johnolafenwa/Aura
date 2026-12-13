# Contract Tests

Run real calls through the MIR test runner. Verify the source at the
package level first. Check trusted bodies and functions with runtime
checks before proved functions. Report stubs separately.

Generate bounded sets of Aura literals from a solver model, boundaries
and a seeded search. Reject candidates at the target's entry condition.
A nested failure, an invariant, a postcondition or another trap is a
test failure. Report the exact arguments so the caller can repeat it.

Use temporary sibling modules to keep package imports and private names
available. Remove each temporary file as soon as lowering completes.

## Limits

The generator handles scalar parameters and lists of scalars. A method
needs a receiver, a generic function needs a type argument and a mutable
parameter needs a binding. Report those signatures as skips. Z3 searches
integer and Boolean conditions. The runtime checks every model against
the actual Aura clauses.

A public `lower_path_with_source_to_checked_mir(path: &Path, source: &str)
-> Result<CheckedMirModule>` would let the test runner reuse a checked
module without a temporary file. The current runner needs write access
beside the source because only the path loader returns a checked module.

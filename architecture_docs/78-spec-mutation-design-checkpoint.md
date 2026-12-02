# Checkpoint 78: Spec Mutation Testing

## Interface

`aura verify --mutate` collects single edits from parsed function bodies.
The library accepts source text and a path, lists edits with stable operator
IDs and source spans, and classifies verifier outcomes. The CLI discovers
files, schedules jobs, optionally runs tests in package copies, and renders
human or JSON reports. It invokes public compiler parsing and verification
interfaces. Mutants do not use the proof cache.

Each edit preserves the source bytes outside its span. Contract clauses,
assertions, decorators, and non-executable specification bodies are outside
the traversal. The default selection includes contracted functions.
A seed determines which candidates are retained when the run is capped.
The report sorts edits by source position and operator.

## Error Cases

An invalid input file or infrastructure error fails the command. A mutant
with a compile error is invalid. A failed check on a previously proved
target kills the mutant. A timeout or unsupported check leaves it undecided.
The score divides kills by kills plus survivors, including survivors whose
package tests pass. The optional test outcome is recorded separately.

## Scope

This tool samples edits and does not prove semantic equivalence. An edit
can duplicate behavior already represented by another edit. Package tests
observe a copy of the original project with one source file changed.

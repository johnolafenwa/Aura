# Checkpoint 78: Spec Mutation Testing

## Interface

`aura verify --mutate` collects single edits from parsed function bodies.
The library accepts source text and a path, lists edits with stable operator
IDs and source spans, and classifies verifier outcomes. The CLI discovers
files, schedules jobs, optionally runs tests in package copies, and renders
human or JSON reports. It invokes public compiler parsing and verification
interfaces. Each CLI worker uses the public function report to confirm
the exact target. A trusted or runtime-checked body produces no survivor.
Mutants do not use the proof cache.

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

## Public API Gaps

The implementation uses the existing public surface. These additions would
remove its current limits:

- `ast::Expr::source_range(&self) -> Option<Range<usize>>` and
  `ast::Stmt::source_range(&self) -> Option<Range<usize>>` would give exact
  half-open source byte ranges for written nodes. An accompanying
  `ast::Expr::operator_range(&self) -> Option<Range<usize>>` would identify
  an operator's tokens, including a single binary operator. The current
  `Span` only records the start position. The tool recovers ranges from
  the original text and skips edits it cannot place, such as operators
  inside interpolated strings.
- `resolve_call_arguments(path: &Path, source: &str)
  -> Result<Vec<ResolvedCallArguments>>` would expose the source byte
  range of each call and the pairs of written arguments with equal
  resolved types and compatible ownership modes. This would extend
  argument swaps to imported, generic, indirect, and method calls.
  Today the tool compares the written parameter types of direct local
  declarations.
- `verification_targets(path: &Path, source: &str)
  -> Result<Vec<VerificationTarget>>` would map each written body range
  to its exact verifier function name. Today the tool constructs names
  for local declarations and skips trait implementations whose owner
  requires import, alias, or generic resolution.
- `verify_path_with_source_read_only(path: &Path, source: &str,
  options: &verify::Options, deadline: Option<Instant>)
  -> Result<Option<verify::Report>>` would run verification without
  writing a package lockfile. It would stop all solver work and return
  `Ok(None)` at the deadline. The existing public API applies its timeout
  to each solver query and can write the lockfile. The CLI uses a child
  process for each wall-clock limit and an independent package copy per
  worker so solver runs never share a writable lockfile.

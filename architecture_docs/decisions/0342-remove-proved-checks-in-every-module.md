# ADR-0342: A build removes proved checks in every source module

Status: Accepted.

## Context

ADR-0306 made `aura build` leave out the checks it proves. Two gaps showed up
in the first larger package, a DEFLATE decompressor of six modules:

- Only the entry module's checks could go. The checks of an imported module
  stayed, whatever was proved about them, so a library gained nothing.
- A list write `xs[i] = v` kept its bounds check even when proved.

A third problem hid both. An erased check, one that no run makes, such as a
class invariant at a function boundary, keeps every check of the program while
it is open. A build gave it one second like any other, and nothing after three
undecided checks in the function.

## Decision

- **Every source module.** With `Options::prove_sites`, a function of an
  imported source module is verified and may lose its proved checks. Its proof
  stands on the same ground as one in the entry module: its own `requires`,
  which still run, and invariants whose every erased check the build asks
  about.
- **Not the standard library.** Its checks stay, so a build does not prove the
  library again for each program.
- **Not a `@trusted` body**, nor a closure written in one. Nothing proves its
  own checks. Its erased checks are proved as in any other body, since the rest
  of the program relies on them.
- **Scalar list writes.** `ListOp::SetIndexScalar` gets a removable site. As
  with reads, the operation keeps its checked form in MIR and carries the
  `%proved` mark on its line argument. Native code reads the mark. An index
  that may be negative keeps the check, because the check also turns it into a
  position from the start.
- **Erased checks get the full limit.** In a build with a short limit they get
  a second attempt with the limit of `aura verify`, and the limit on undecided
  checks does not skip them.

## Consequences

- The decompressor's benchmark drops 570 checks and runs 1,577 million
  instructions instead of 5,671 million.
- A first build proves the imported modules too, so it takes longer. Later
  builds read the proof cache.
- One open erased check still keeps every check of the program. The build names
  the functions that hold such checks, since the program can be many times
  slower with every check in it.
- Writes of other element types, such as `str`, keep their check.

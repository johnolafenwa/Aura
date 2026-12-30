# Leaving Out the Conditions of Proved Checks

Release builds leave out the whole of a proved check, not only its stop.
[ADR-0350](decisions/0350-proved-conditions-are-not-computed.md) covers the
conditions, and [ADR-0351](decisions/0351-callers-prove-entry-checks.md) the
`requires` and class invariants checked on entry.

## Path of a Check

1. `mir.rs` lowers the program with marks around the code of each check.
2. `verify_exec.rs` makes each mark a site. `region_begins` asks whether the
   code only reads, and `copy_to_region` adds every check made inside it.
3. `verify_entry.rs` finds the functions whose every use is a proved call,
   and adds their entry checks to the proved sites.
4. `mir_checks.rs` turns the proved branches into jumps. It then calls
   `mir_check_regions.rs`, which cuts the marked code nothing else reads and
   joins the blocks around it.
5. The marks go, whether or not their code did.

## Where a Check Stays

| Case | Reason |
| --- | --- |
| The condition calls a function that is not a `spec def` | It may print or change something. |
| A step inside the condition is open | Later proofs rely on that step having passed. |
| The function is also a value, a task, a trait method or a C export | Those calls are not proved. |
| A `@trusted` body calls the function | Its calls are not proved. |
| The function is in an imported module | Removal looks at the entry module only. |
| Any erased check of the program is open | The whole program keeps its checks. |

## Tests

`mir_check_regions_tests.rs` has a test for each case that keeps a check, and
for each kind of code that goes. The differential tests gained two programs.
`whole_conditions` loses every condition of a class. `trap_requires` must
still stop at a `requires` that one call does not prove.

## Gaps Left

- Checks of imported modules stay.
- An invariant check that the verifier adds where a value enters a queue or
  a shared cell has no mark, so it stays.

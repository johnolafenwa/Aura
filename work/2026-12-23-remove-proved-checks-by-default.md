# Remove Proved Checks By Default

Date: 2026-12-23

## Goal

`aura build` leaves out the checks it proves can never fail, as ADR-0220
decided for release builds once the differential tests pass.

## Work Completed

- `crates/aura/src/proved_checks.rs` decides which build removes checks.
  `--keep-proved-checks` opts out. See
  [ADR-0306](../architecture_docs/decisions/0306-release-builds-remove-proved-checks.md)
  and [checkpoint 97](../architecture_docs/97-proved-check-removal-default-design-checkpoint.md).
- `Options::sites_only` solves only removable sites and erased checks, and
  skips a site once one of its paths is open.
- `Options::undecided_limit` stops asking the solver about a function after
  that many undecided checks. A plain build uses three, with one second's
  worth of solver steps for each check.
- The differential driver passes `--keep-proved-checks` to its checked build
  and shows its tally on the workflow's page.
- The WebAssembly check compares builds with and without proved checks.

## Verification

- New tests: `proved_checks::tests`, `build_verification.rs` (which flags
  remove checks, and a build without a solver), `verify_status_tests.rs`
  (the undecided limit, and a site with an open path).
- The weekly comparison passed over the full corpus on Linux, macOS and
  Windows on 2026-12-21, before the changes merged since. The pull request
  links the full runs on this code.
- A local Linux run of the first 388 programs compared 211, with no
  difference and 1,433 checks removed. The others prove nothing or fail
  verification, so no default build of them removes a check.
- For those 211, with a release compiler and four builds at a time, a
  first plain build took 0.11 s longer in the median than one that keeps the
  checks. Six took more than 10 s longer, the slowest 24 s. Plain builds
  removed 1,394 of the 1,433.

## Follow-up

- One open erased check keeps every check of a program. A program that
  imports `http` removes nothing, because the invariant of `http.Response`
  is open in `Client.send`.
- Freestanding builds are not verified first and have no differential run.

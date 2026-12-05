# Spec Quality: Lints, Examples and `aura spec`

Date: 2026-12-05.

## Goal

Phase 4 of the proof-driven roadmap (checkpoint 70): catch contracts that
say too little. This note covers the spec lints, `example` clauses and
`aura spec`. Spec mutation testing is checkpoint 78; `aura test --contracts`
is separate work.

## Work Completed

- `verify_lints.rs`: AU5170 missing contract, AU5171 `ensures` that reads
  only inputs, AU5172 `ensures` that holds with the body erased, AU5173
  `requires` that no check of a proved body needs. `Options::spec_lints`
  (`Off`, `Warn`, `Error`) and `Options::solver_lints`. `@allow("name")`
  is taken off the decorator list by `proof_markers.rs` (AU2156).
- `example condition` clauses become hidden functions
  `__aura_example_<n>_<name>`. The verifier asks whether the contracts rule
  the example out and inverts the answer (AU5174, fix `fix-example`).
  `aura test` runs each example, including those of `src/` modules when it
  has no paths. AU2157 for an example in a loop or a trait method.
- `aura spec` runs the verifier with `Options::spec_only`: entry contracts,
  examples and the body-free lints.
- `aura verify --strict` and `--no-lints`; the JSON report has `lints`.
  Diagnostics with warning severity render as `warning[CODE]`.
- Checkpoint 72, ADR-0231 to ADR-0233, the Verification manual page, the
  diagnostics page, the tools appendix of the book, the editor grammar, and
  `examples/tooling/contract_examples.au`.

## Verification

- `cargo test -p aura-compiler --lib`: all pass except
  `package_io_helpers_cover_local_error_paths`, which fails only as root.
- `cargo test -p aura --test cli verify_`: 17 pass.
- `python3 scripts/check_doc_examples.py` on the edited pages passes.

## Follow-Up

- The level setting in `Aura.toml` maps `off`, `contracts` and `strict` to
  `SpecLints`; the build gate lands with that work.
- Mutation scores are in [2026-12-05-mutation-scores.md](2026-12-05-mutation-scores.md).
- Reserved and unused: ADR-0234, AU5175 to AU5179, AU2158, AU2159, AU2163,
  AU2164.

# Checkpoint 74: Library Contracts

## Interface

Host contracts live in `crates/aura-compiler/std/contracts/<module>.au`
and are listed in `SOURCES` of `host_contracts.rs`. `host_contracts::attach`
copies their clauses onto the host declarations of every registry and
imported namespace. `has_contract(name)` tells MIR and the runtime-op
resolver to keep the forwarding wrapper, which lowers the clause checks
around a direct runtime op call. Contracted wrappers report the contract
file as their source path, `<std>/contracts/<module>.au`.

`aura verify --std <module|all>` runs `verify_std_module` on the checked
std source of a module (`std_source_modules()` lists them), prints the
open checks of failed functions, and exits 1 when one exists. Host
forwarders are not verified.

`Obligation::library` marks a library `requires` (callee in another builtin
root module) and `Array`/`tensor` member checks. `Obligation::is_written()`
excludes them; `ObligationReport::library` carries the flag.

## Error Cases

A contract declaration that is not `@trusted`, has a statement other than a
clause, has no clause, names no host function, or differs from the host
signature fails the `every_contract_file_checks` test. A broken host clause
traps with `AU4009` at run time.

## Scope

Contracts today: `random` secure functions, `numbers`, `collections` lengths,
`simd` integer lanes and `to_list`, prelude `Ord` and integer `From`. Not
covered: `iter` (no provable facts), float SIMD (NaN), SIMD loads and stores
(lowered to element access), clauses that call non-spec methods, other host
modules (wave 2).

## Tests

`verify_library_tests.rs` (assumed host contract, runtime-checked library
requires, own requires still failing, ensures reaching callers, list
`.len()` in clauses, Array shape obligations, std modules proving their own
contracts) and `host_contracts_tests.rs`. Fixtures
`random_invalid_secure_bounds` and `random_negative_secure_bytes` expect
`AU4009`.

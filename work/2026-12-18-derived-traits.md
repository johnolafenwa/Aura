# Derived Eq, Hash, Ord, Display, And Generic JSON Codecs

## Goal

John's 2026-12-17 pick: "More derives. Eq, Hash, Ord and Display, plus JSON
codecs for generic types." Piece C15 of the 2026-12-17 split. Numbers:
ADR-0300 to ADR-0302, checkpoint 95, AU2250 to AU2269.

## Work Completed

- Prelude `Eq` (default `eq` is `==`) and `Hash` traits, with impls for the
  builtin scalars and `str`.
- `sema/std_derive.rs`: bodyless `impl Eq/Hash/Ord/Display` for classes and
  enums, generic types included. `AU2250` rejects an `Eq` that defines `eq`.
- `json_derive.rs`: generic classes and enums. `json.Codec` impls for
  scalars and `str` in `std/json.au`, plus `__inline` and `__def_name`.
- MIR: receiverless forwarders of generic derived impls resolve per type
  through the type-parameter specialization pass.
- Fixtures: `run-pass/derive_eq_hash_ord_display`,
  `run-pass/derive_generic_json_codec`, seven `check-fail/derive_*`, and
  updated `json_derive_*` diagnostics.
- Docs: manual derived implementations section, JSON generic codecs, the
  diagnostics table, sorting, current limits, book chapters 10.2 and 16.4,
  `examples/traits/derives.au`.

## Verification

- Both fixtures give the same output from `aura run` and a direct-backend
  build.
- `aura verify examples/traits/derives.au`: the derived methods prove. The
  `sorted` call in `main` keeps one unproved overflow check, as `sort`
  through any user `lt` does.
- `cargo test -p aura-compiler --lib`.

## Follow-Up

- `Box(item=1, best=None)` without an annotation fails in MIR (`AU4001`).
- A `view` of a narrowed `str | None` field ends a parent loan early in MIR.
- `sort` through a user `lt` leaves an overflow check unproved.
- `list[T]` and `dict[str, T]` have no `json.Codec`, because a hand-written
  generic impl cannot call `T.decode`.

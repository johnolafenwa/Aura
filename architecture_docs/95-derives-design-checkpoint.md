# Derived Traits

This checkpoint covers derived `Eq`, `Hash`, `Ord`, and `Display`, and the
derived `json.Codec` for generic types. Decisions: ADR-0300, ADR-0301,
ADR-0302. Diagnostics: `AU2046` for refused derives and `AU2250` for an
`Eq` that replaces `eq`. AU2251 to AU2269 stay reserved.

## Passes

Before checking, three passes write bodyless implementations as Aura
source, each parsed at its own line offset:

| Pass | Traits | Line offset |
| --- | --- | --- |
| `sema/tensor_derive.rs` | `tensor.Module` | 1.5e9 |
| `sema/std_derive.rs` | `Eq`, `Hash`, `Ord`, `Display` | 1.75e9 |
| `sema/json_derive.rs` | `json.Codec` | 1e9 |

`std_derive` runs before `json_derive`, which rejects any bodyless
implementation left over. It imports the prelude trait it implements, so a
derived `Ord` does not wait for the missing-name retry. A checker error
inside generated source maps to the `impl` line.

## Generated Shapes

- `Eq`: an empty implementation that keeps the trait default `self == other`.
- `Hash`: `def hash(self)` folds field hashes into `h`.
- `Ord`: four methods call `__aura_ord_N(a, b) -> int32`, a three-way
  comparison. An enum adds `__aura_ord_N_rank`. A `T | None` field of a
  concrete type uses `match ... case X as v`. A field of a type parameter
  uses `is None` and a `view`, because a type parameter is not a pattern
  type.
- `Display`: an f-string per class, or a `match self` per enum.

## Generic `json.Codec`

Generic helpers take the implementation's parameters, bounded by the
trait as the user named it, such as `json.Codec`. A bound spelled through
the pass's private module binding does not resolve in MIR's bound checks.

The derived `decode` and `schema` are forwarders. MIR skips them like
deferred delegation methods. `mir_delegation::associated_alias` returns a
`__aura_forwarded_call` placeholder with the helper and the concrete type
arguments, and `mir_type_param_calls` turns it into a specialized helper
copy. The checker records uses inside a forwarder with an owner, so they
need no concrete type there.

## Known Gaps

- `Box(item=1, best=None)` with no annotation infers a type whose MIR trait
  lookup fails (`AU4001`). An annotated binding works. This predates the
  derives.
- A `view` of an `str | None` field narrowed by `is None` ends a parent loan
  early in MIR. The derived `Ord` avoids the shape.
- `sort` through a user `lt` leaves one overflow check unproved in the
  caller. This predates the derives.

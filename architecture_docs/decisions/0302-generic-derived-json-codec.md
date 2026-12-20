# ADR-0302: Derived `json.Codec` For Generic Types

Status: Accepted

## Context

A derived `json.Codec` rejected generic classes and enums. A generic body is
erased, and `decode` and `schema` have no receiver to dispatch on, so a
generic implementation could not call `T.decode` (MIR specializes only
module-level functions).

## Decision

`impl[T] json.Codec for Page[T]` derives for every specialization.

- Each type parameter gets the bound `json.Codec`, after the type's own
  bounds and the implementation's.
- Helpers whose types mention a parameter are generic helpers, called with
  explicit type arguments. A field of type `T` uses `json.encode`,
  `json.decode[T]`, and `json.schema[T]`.
- The derived `decode` and `schema` are forwarders: one statement,
  `return helper[T](...)`. `sema::delegation::forwarded_associated` finds
  such a receiverless method of a generic implementation in generated
  source. MIR does not lower it. A use resolves to a placeholder that names
  the helper and the implementation's type arguments, and the
  type-parameter specialization pass turns it into a copy of the helper for
  those types. This covers `json.decode[Page[int64]]`, a call through a
  bound in a generic function, and `Page[str].decode(...)`.
- A type parameter's schema is inlined, with its `$defs` merged up. A
  recursive generic type appears once under `$defs`, named from its type
  arguments, such as `Tree_integer` or `Tree_Point`.
- The `json` module implements `json.Codec` for `bool`, `str`, the integer
  types up to `int64` and `uint32`, and both floats.

## Consequences

A list or dictionary has no `json.Codec`, so `Page[list[int64]]` needs a
wrapper class. A hand-written generic implementation still cannot call
`T.decode` inside a method.

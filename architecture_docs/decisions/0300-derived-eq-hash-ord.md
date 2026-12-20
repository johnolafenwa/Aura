# ADR-0300: Derived `Eq`, `Hash`, And `Ord`

Status: Accepted

## Context

A class or enum got an order only from four hand-written `Ord` methods, and
Aura had no hash a program could call. Agents write most Aura code, and a
bodyless `impl` already derived `json.Codec` and `tensor.Module`.

## Decision

Add two prelude traits:

```text
trait Eq:
    def eq(self, other: Self) -> bool:
        return self == other

trait Hash:
    def hash(self) -> uint64
```

A bodyless `impl Eq`, `impl Hash`, or `impl Ord` for a class or enum of the
same module derives the methods. A new pass, `sema/std_derive.rs`, writes
them as Aura source before checking, as the `json.Codec` pass does, so both
backends and the verifier see ordinary methods.

- `Eq` keeps the default `eq`. `==` stays structural everywhere: sets,
  dictionary keys, `in`, and pattern equality do not dispatch through a
  trait. An `Eq` implementation that defines `eq` is `AU2250`, so `eq`
  always agrees with `==`.
- `Hash` folds each field's hash, in declaration order, into a `uint64` with
  `h = (rotl(h, 5) ^ x) * 0x517cc1b727220a95` from the FNV offset basis. An
  enum mixes the variant index first. Integers hash with the splitmix64
  finalizer of their two's-complement bits, and `str` with 64-bit FNV-1a of
  its UTF-8 bytes. The hash is deterministic across runs and platforms of
  one release, and is not the keyed SipHash of `dict` and `set`. Floats and
  `Duration` have no `Hash`.
- `Ord` compares fields in declaration order and enum variants in
  declaration order before their payloads. Floats use a total order with NaN
  after every number, as `sort` does. `bool` orders `false` first, `T | None`
  orders `None` first, and lists and tuples compare element by element.
  `impl Ord for T` means `impl Ord[T] for T`.
- A generic type derives for every specialization, `impl[T] Ord for Box[T]`.
  The pass adds `T: Ord[T]` or `T: Hash` to each parameter.
- A field type with no hash or order is `AU2046` and names the field. A
  generated `lt` or `hash` call on a type without the trait is reported as
  `AU2046` naming that type.

The prelude implements `Eq` for the integer types, both floats, `bool`, and
`str`, and `Hash` for the integer types up to 64 bits, `bool`, and `str`.

## Consequences

`list.sort`, `sorted`, `SortedMap`, `Heap`, and the comparison operators work
on a derived type with one line. `Eq` cannot change what `==` means. A
user-defined equality is future work and needs collections to call it.

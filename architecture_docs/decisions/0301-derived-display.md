# ADR-0301: Derived `Display`

Status: Accepted

## Decision

A bodyless `impl Display for T` writes `display` for a class or enum of the
module. A class renders as `Name(field=value, ...)` with the fields in
declaration order. An enum renders as `Name.Variant` or
`Name.Variant(payload, ...)`. Each field renders through an f-string, so a
field type with its own `Display` uses it.

The structural rendering of a type without `Display` sorts class fields by
name. The derived one keeps declaration order. A derived `Display` also lets
the type satisfy a `T: Display` bound and become a `dyn Display`.

The ADR-0055 rules still apply: a generic target covers every
specialization and its parameters carry no bounds.

## Consequences

Field values are not quoted, as in the structural rendering.

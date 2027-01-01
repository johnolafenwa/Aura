# ADR-0398: A loan of a statement ends with its use

Status: Accepted.

## Context

`aura check` accepted these programs, and `aura build` refused them:

- `return parts[-1].clone() if len(parts) > 0 else ""`: the loan of the
  element began in one arm and ended after both.
- `for i in range(rows[0].len()):` with a body that writes `rows`: the loan
  for the bound lived as long as the loop.
- `a[i].b[j].f = a[i].b[k].f + 1`: the loan of the target began before the
  right side read the same list.
- `x * 2 + y` with a `float32` `y`: the literal's product was `float64`.

## Decision

- Each arm of a conditional expression has a loan scope of its own. So do the
  bounds of a counted loop.
- An assignment to a nested element whose right side names the same root
  evaluates the selectors, then the right side, and begins its loans last. A
  compound assignment reads the current value before the right side.
- Arithmetic on literals alone takes the type of the other operand.

## Alternatives

- **Refuse these programs in the checker.** Nothing in them is ambiguous, and
  the same statements were accepted one level less deep.

## Consequences

If the right side fails, a nested position out of range is no longer reported
first. An assignment one level deep already worked this way.

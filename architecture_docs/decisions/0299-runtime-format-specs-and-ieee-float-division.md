# ADR-0299: Run-Time Format Specs And IEEE Float Division

Status: Accepted.

## Context

F-string format specifications were static text, so a column width taken
from data needed manual padding. Float `/`, `//`, and `%` by zero stopped
the program, unlike IEEE 754 and every mainstream language with floats.

## Decision

### Run-Time Format Specs

A format specification may contain replacement fields:
`f"{value:>{width}.{digits}f}"`. The parser writes the part as a hidden
call `%format(value, f">{width}.{digits}f")`. The checker types the value,
which must be a number, `str`, or `bool` (`AU2233`), and the spec, an
ordinary f-string. MIR has a `MirFormatPart::Dynamic` part with a value
operand and a `str` spec operand. Both backends format with the runtime's
spec formatter. A spec that is malformed or does not suit the value stops
the program with `AU4001`. A field inside a spec has no spec of its own,
`AU1101`. The value is evaluated before the spec's fields.

The verifier treats a dynamic part as an unknown `str`.

### IEEE Float Division

Float `/`, `//`, and `%` by zero follow IEEE 754 on both backends and in
constant evaluation. `x / 0.0` is infinity with the sign of `x`, `0.0 / 0.0`
is NaN, `x // 0.0` is the division's infinity or NaN, and `x % 0.0` is NaN.
`divmod` follows the same rules. Integer division by zero still stops the
program. MIR float division carries no trap, and the verifier creates no
division-by-zero obligation for it.

Elementwise `Array` float division by zero still stops the program.

## Tests

- `tests/fixtures/run-pass/fstring_runtime_spec.au` on both backends.
- `tests/fixtures/check-fail/fstring_runtime_spec_class.au`.
- `tests/fixtures/run-pass/float_modulo_by_zero.au`,
  `leaf_float_division_by_zero.au`, `float_floor_division_by_zero.au`,
  `simd_lane_divides_by_zero.au`.
- `crates/aura/tests/cli.rs`:
  `run_and_direct_backends_give_ieee_float_floor_division_by_zero`.
- `verify_tests.rs`: `float_division_by_zero_needs_no_check`.

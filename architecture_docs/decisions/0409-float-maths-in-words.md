# ADR-0409: Float maths passes plain words and keeps one math library

Status: Accepted.

## Context

A `math` call in a native program took about 120 ns. The call made a box for
each argument, filled an argument buffer, entered the runtime and made a box for
the result. The function itself takes 5 to 15 ns. `numbers.Complex` is written
with these functions, so its methods took 270 to 1,200 ns.

LLVM has intrinsics for most of these functions. They call the platform's math
library, whose last bits differ between Linux, macOS and Windows.

## Decision

- Each `float64` function of `math` has a runtime entry that takes and returns
  plain words (`native_float_math.rs`). It calls the function the boxed entry
  and the interpreter call, so all three give the same bits and failures.
- The library stays the bundled Rust port of musl's, on every platform. No
  transcendental function uses an LLVM intrinsic.
- `sqrt`, `floor`, `ceil`, `trunc`, `copysign` and the three predicates are
  written in line, because IEEE 754 fixes their result.
- An entry enters no runtime boundary before it fails, since nothing it calls
  can stop, suspend or unwind.
- `**` on floats and integers has entries of the same kind.

## Alternatives

- LLVM intrinsics: a little faster where the platform has a vector library, and
  different results by platform.
- Our own correctly rounded functions: the best results, and a large project.

## Consequences

- A program prints the same maths results everywhere, which the manual now
  states.
- An update of the `libm` crate can change last bits, so it needs a line in the
  changelog.

# API Index

This page lists every public builtin constant, function, method, module type,
and builtin enum that the manual documents. Each entry gives the exact
signature and a one-line summary. The linked manual pages have the examples
and full rules.

`assert condition` and `assert condition, message` are statements, not
callable APIs. [Assertions](/manual/assertions) covers their typing, lazy
message evaluation, `AU4001`, cleanup, and matching behavior across backends.

## Top-Level Builtins

| API | Signature | Behavior |
| --- | --- | --- |
| `print` | `print(value) -> None` | Renders `value` and writes it with a newline. |
| `eprint` | `eprint(value) -> None` | Renders `value` as `print` does and writes it with a newline to standard error. |
| `range` | `range(stop: int64) -> Range`; `range(start: int64, stop: int64) -> Range`; `range(start: int64, stop: int64, step: int64) -> Range` | Integer range that excludes the end value. A `step` counts by that amount; a negative step counts down; a zero step stops the program. |
| `cancelled` | `cancelled() -> bool` | Returns whether the current task is cancelled. |
| `yield_now` | `yield_now() -> None` | Yields the current lightweight task to the scheduler. |
| `sleep` | `sleep(duration: Duration) -> None` | Suspends the current task through the scheduler. |
| `select` | `select(source, ...) -> SelectOutcome[Q, T]` | Waits on one or more positional sources. Each source is a Queue, a Task, or a relative Duration. Cancellation wins. Otherwise the ready source with the lowest index wins. |
| `wait_any` | `wait_any(tasks: list[Task[T]], timeout: Duration = ...) -> WaitAny[T]` | Waits for the first task outcome. When `T` is non-repeatable, it consumes the list and abandons the rights of the tasks it does not choose. `wait_any([])` returns `TimedOut` immediately. |
| `wait_all` | `wait_all(tasks: list[Task[T]], timeout: Duration = ...) -> WaitAll[T]` | Waits for all tasks, the first task error, the timeout, or cancellation. When `T` is non-repeatable, it consumes the list. |
| `abs` | `abs(value: number) -> number` | Absolute value of an integer or a float. |
| `min` | `min(left: T, right: T, ...) -> T` for a number or `str`; `min(values: list[T]\|set[T]\|Span[T]\|Range\|Array[T]) -> T` | The smallest of two or more values of one numeric type or of `str`, or the smallest element of a collection. A `str` result is a copy. An empty list, set, span, or Range is `AU4001`. |
| `max` | `max(left: T, right: T, ...) -> T` for a number or `str`; `max(values: list[T]\|set[T]\|Span[T]\|Range\|Array[T]) -> T` | The largest of two or more values of one numeric type or of `str`, or the largest element of a collection. A `str` result is a copy. An empty list, set, span, or Range is `AU4001`. |
| `sum` | `sum(values: list[T]\|set[T]\|Span[T]\|Range\|Array[T]) -> T` | Adds the elements left to right with checked arithmetic. An empty collection gives zero. |
| `any` | `any(values: list[bool]\|set[bool]\|Span[bool]) -> bool` | Whether some element is `true`. Stops at the first `true`. |
| `all` | `all(values: list[bool]\|set[bool]\|Span[bool]) -> bool` | Whether every element is `true`. Stops at the first `false`. |
| `sorted` | `sorted(values: list[T]\|Span[T]\|set[T]\|Range, *, key: def(T) -> K = ..., reverse: bool = false, compare: def(T, T) -> int64 = ...) -> list[T]` | A new list of the elements in stable sorted order, as `list.sort` orders them. The argument stays usable. An iterator argument is collected first. |
| `reversed` | `reversed(values: list[T]\|Span[T]\|Range) -> list[T]` | A new list of the elements in reverse order. |
| `list` | `list(values: list[T]\|Span[T]\|set[T]\|Range) -> list[T]` | A new list of the elements in iteration order. |
| `sqrt` | `sqrt(value: float32|float64) -> float32|float64` | Square root. |
| `round` | `round(value: T) -> T` for integers; `round(value: float32\|float64) -> int64` | Returns an integer unchanged. Rounds a float to the nearest integer, with ties to even. |
| `divmod` | `divmod(left: T, right: T) -> (T, T)` for one exact integer or float type | Returns the floor quotient and the remainder. The remainder takes the sign of the divisor. |
| `parse_int32` | `parse_int32(text: str) -> Result[int32, str]` | Parses a signed 32-bit integer. |
| `parse_int64` | `parse_int64(text: str) -> Result[int64, str]` | Parses a signed 64-bit integer. |
| `parse_float64` | `parse_float64(text: str) -> Result[float64, str]` | Parses a 64-bit float. |
| `ord` | `ord(text: str) -> int64` | The Unicode scalar value of a one-character string. Any other length stops the program with `AU4003`. |
| `chr` | `chr(code: int64) -> str` | The one-character string for a Unicode scalar value. A surrogate, negative, or too-large code stops the program with `AU4003`. |
| `len` | `len(value: str\|list[T]\|dict[K, V]\|set[T]\|Array[T]) -> int64` | Returns the same `int64` as the value's own `len()` method. |
| `str` | `str(value) -> str` | Renders `value` exactly as `print` and f-string interpolation do. |

## Foreign Declarations

Foreign function interface declarations, or FFI declarations, are direct calls
that a package authorizes. They are not builtins and not first-class function
values. The binding package supplies their names and exact signatures.

| Surface | Signature | Behavior |
| --- | --- | --- |
| C function | `extern "C" def name(...) -> R` | Synchronous call with no body to the process-global symbol of the same name. |
| Opaque handle | `extern "C" opaque class Handle` | Wraps a non-null foreign pointer. The handle is not Copy, not cloneable, and not Transfer. |
| str view | `text: str` | Passes a temporary const UTF-8 pointer and a byte length. An empty string is `(NULL, 0)`. No NUL terminator is promised. |
| Byte view | `bytes: list[uint8]` | Passes a temporary const pointer and a byte length. An empty list is `(NULL, 0)`. |
| Mutable byte view | `bytes: mut list[uint8]` | Copies into a same-length scratch buffer and back out. The writeback happens after the native call returns and before the result is validated. |
| Consuming handle | `handle: own Handle` | Moves the opaque handle into a foreign call that closes or frees it. |

[FFI](/manual/ffi) has the full scalar table, the manifest report, the
safety boundary, diagnostics, and backend rules.

## Scalars And str

| API | Signature | Behavior |
| --- | --- | --- |
| `float64.sqrt` | `sqrt() -> float64` | Square root of the receiver. |
| integer `.to_float` | `to_float() -> float64` | Converts any integer type with IEEE-754 round-to-nearest, ties-to-even. The result may round. |
| integer wrapping methods | `wrapping_add(rhs)`, `wrapping_sub(rhs)`, `wrapping_mul(rhs)` | Two's-complement arithmetic that wraps at the type's fixed width. Operands and result share one type. |
| integer saturating methods | `saturating_add(rhs)`, `saturating_sub(rhs)`, `saturating_mul(rhs)` | Arithmetic that clamps to the declared width. Operands and result share one type. |
| integer wrapping shifts | `wrapping_shl(count)`, `wrapping_shr(count)` | `count` has the receiver's type. Left shift discards high bits. Right shift matches `>>` once the count is validated. |
| integer saturating shifts | `saturating_shl(count)`, `saturating_shr(count)` | `count` has the receiver's type. Left shift clamps. Right shift matches `>>` once the count is validated. |
| scalar `.to_string` | `to_string() -> str` | Available on `bool`, the integer types, `float32`, and `float64`. |
| `Duration.ms` | `Duration.ms(value: int64) -> Duration` | Builds an exact signed Duration from milliseconds. |
| `Duration.seconds` | `Duration.seconds(value: int64) -> Duration` | Builds an exact signed Duration from seconds. |
| `Duration.minutes` | `Duration.minutes(value: int64) -> Duration` | Builds an exact signed Duration from minutes. |
| `Duration.to_ms` | `to_ms() -> float64` | Converts the exact nanosecond count to the nearest binary64 milliseconds, ties-to-even. The result may round. |
| `Duration.to_seconds` | `to_seconds() -> float64` | Converts the exact nanosecond count to the nearest binary64 seconds, ties-to-even. The result may round. |
| `str.len` | `len() -> int64` | Counts Unicode scalar values in O(n) time. |
| `str.byte_len` | `byte_len() -> int64` | Returns the UTF-8 byte count in O(1) time. |
| `str.to_bytes` | `to_bytes() -> list[uint8]` | Returns a fresh list of the receiver's exact UTF-8 bytes. |
| `str.from_bytes` | `from_bytes(bytes: list[uint8]) -> Result[str, bytes.Error]` | Validates UTF-8 strictly. Returns a fresh str, or an error with the offset of the first invalid byte. |
| `str.contains` | `contains(text: str) -> bool` | `true` when the receiver contains `text`. |
| `str.starts_with` | `starts_with(text: str) -> bool` | Tests for a prefix. |
| `str.ends_with` | `ends_with(text: str) -> bool` | Tests for a suffix. |
| `str.split` | `split(text: str) -> list[str]` | Splits at each occurrence of `text`. |
| `str.replace` | `replace(from: str, to: str) -> str` | Returns a new string with the replacements applied. |
| `str.to_lower` | `to_lower() -> str` | Converts to Unicode lowercase. |
| `str.to_upper` | `to_upper() -> str` | Converts to Unicode uppercase. |
| `str.strip_prefix` | `strip_prefix(text: str) -> str \| None` | Returns the rest of the string when the prefix matches, or `None` when it does not. An empty rest is a present `""`. |
| `str.strip_suffix` | `strip_suffix(text: str) -> str \| None` | Returns the rest of the string when the suffix matches, or `None` when it does not. An empty rest is a present `""`. |
| `str.trim` | `trim() -> str` | Removes leading and trailing Unicode whitespace. |
| `str.trim_start` | `trim_start() -> str` | Removes leading Unicode whitespace. |
| `str.trim_end` | `trim_end() -> str` | Removes trailing Unicode whitespace. |
| `str.split_once` | `split_once(separator: str) -> (str, str) \| None` | Splits at the first occurrence of `separator`. Returns `None` when it is absent. An empty `separator` traps with `AU4003`. |
| `str.rsplit_once` | `rsplit_once(separator: str) -> (str, str) \| None` | Splits at the last occurrence of `separator`. Returns `None` when it is absent. An empty `separator` traps with `AU4003`. |
| `str.lines` | `lines() -> list[str]` | Splits at each `\n` and removes one `\r` before each `\n`. A final line terminator adds no empty line. An empty string has no lines. |
| `str.split_whitespace` | `split_whitespace() -> list[str]` | Splits on runs of Unicode whitespace and drops empty parts. |
| `str.chars` | `chars() -> list[str]` | Each Unicode scalar value as a one-character string, in order. An empty string gives an empty list. |
| `str.char_at`, `text[index]` | `char_at(index: int64) -> str` | The character at a position, as a one-character string. A negative index counts from the end. Traps with `AU4003` outside the string. Constant time for ASCII text. |
| `str.find` | `find(text: str) -> int64 \| None` | Index of the first occurrence of `text`, counted in Unicode scalar values. O(n). Returns `None` when it is absent. An empty `text` returns `0`. |
| `str.count` | `count(text: str) -> int64` | Number of non-overlapping occurrences of `text`. An empty `text` traps with `AU4003`. |
| `str.repeat` | `repeat(count: int64) -> str` | Concatenates `count` copies. A negative `count` traps with `AU4003`. A result above the 64 MiB string limit traps with `AU4005` before it allocates. |
| `str.join` | `join(parts: list[str]) -> str` | Joins `parts` with the receiver as the separator. |
| `str.clone` | `clone() -> str` | Returns a new owned string. |

These Duration operators each return a `Duration`:

- `Duration + Duration`
- `Duration - Duration`
- `Duration * int64`
- `int64 * Duration`
- `Duration // int64`

Duration values also support equality and all four ordering comparisons.
Arithmetic is checked on signed i128 nanoseconds.

## Numeric Arrays

In this section, `T` and `U` are each exactly one of `int32`, `int64`,
`float32`, or `float64`. [Numeric Arrays](/manual/numeric-arrays) covers shape,
ownership, diagnostics, and backend behavior.

| API | Signature | Behavior |
| --- | --- | --- |
| `Array[T].zeros` | `zeros(shape: list[int64]) -> Array[T]` | Fresh zero-filled buffer in row-major order, with rank at least one. |
| `Array[T].full` | `full(shape: list[int64], value: T) -> Array[T]` | Fresh buffer filled with `value`. |
| `Array[T].from_list` | `from_list(values: list[T], shape: list[int64]) -> Array[T]` | Copies the shared list into the exact row-major shape. |
| `Array.shape` | `shape() -> list[int64]` | Returns an owned snapshot of the shape. |
| `Array.len` | `len() -> int64` | Total number of elements. |
| `Array.clone` | `clone() -> Array[T]` | Makes an explicit fresh copy of the whole buffer. |
| `Array.get` | `get(index: list[int64]) -> T \| None` | Reads one coordinate. Returns `None` when the coordinate is out of bounds or the rank does not match. |
| `Array.set` | `set(index: list[int64], value: T) -> T \| None` | Replaces one element in place and returns the old scalar. An invalid coordinate or rank traps instead of returning `None`. |
| `Array.fill` | `fill(value: T) -> None` | Fills every element in place, in row-major order. |
| `Array.map` | `map[U](f: def(T) -> U) -> Array[U]` | Applies a repeatable callback eagerly, in row-major order. |
| `Array.sum` | `sum() -> T` | Deterministic reduction in the element type. An empty Array returns zero. |
| `Array.min` | `min() -> T` | Smallest element. An empty Array is `AU4007`. |
| `Array.max` | `max() -> T` | Largest element. An empty Array is `AU4007`. |
| `Array.mean` | `mean() -> float64` | Accumulates in and returns `float64`. An empty Array is `AU4007`. |
| `Array.fast_sum` | `fast_sum() -> T` | Sum in the fixed reordered order, the same on every CPU. May differ from `sum()` in the last digits of a float result. |
| `Array.fast_mean` | `fast_mean() -> float64` | Mean in the fixed reordered order. An empty Array is `AU4007`. |
| Array axis reductions | `sum(axis)`, `min(axis)`, `max(axis)`, `mean(axis)`, `fast_sum(axis)`, `fast_mean(axis)` | Reduces each lane along `axis: int64` and returns an Array with that axis removed. A negative axis counts from the last. An axis outside the rank is `AU4007`. |
| Array elementwise members | `abs()`, `minimum(other)`, `maximum(other)` | Every numeric dtype. `other` is an Array that broadcasts or one element. `abs` of an integer minimum is `AU4002`. |
| Array math members | `sqrt()`, `exp()`, `log()`, `log2()`, `log10()`, `sin()`, `cos()`, `tan()`, `pow(exponent)` | `Array[float64]` only. Each follows the `math` function, and a fault names the element's flat index. |
| Array rounding members | `floor()`, `ceil()`, `trunc()` | `Array[float64]` to `Array[int64]`. An element outside `int64` is `AU4002`. |
| Array conversion | `array as Array[U]`, `to_float()` | The cast converts each element as the scalar cast does and reports the first that fails. `to_float()` converts an integer Array to `Array[float64]`. |
| Array comparison members | `less(other)`, `less_equal(other)`, `greater(other)`, `greater_equal(other)`, `equal(other)`, `not_equal(other)` | Numeric dtypes. Returns `Array[bool]`. |
| Mask members | `any()`, `all()`, `count()`, `logical_and(other)`, `logical_or(other)`, `logical_not()`, `choose(when_true, when_false)` | `Array[bool]` only. `choose` takes each element from `when_true` where the mask is `true`. |
| `Array.dot` | `dot(other: Array[T]) -> T` | Inner product of two Arrays of the same shape. Different shapes are `AU4007`, and integer overflow is `AU4002`. |
| `Array.matmul` | `matmul(other: Array[T]) -> Array[T]` | Matrix product of `[n, k]` with `[k, m]` or `[k]`, or of `[k]` with `[k, m]`. Other shapes are `AU4007`, and integer overflow is `AU4002`. |
| integer Array wrapping methods | `wrapping_add(rhs)`, `wrapping_sub(rhs)`, `wrapping_mul(rhs)` | `rhs` is an Array whose shape broadcasts or a scalar of the same element type. Returns a fresh Array. |
| integer Array saturating methods | `saturating_add(rhs)`, `saturating_sub(rhs)`, `saturating_mul(rhs)` | `rhs` is an Array whose shape broadcasts or a scalar of the same element type. Returns a fresh Array. |

## Numbers

`numbers.BigInt`, `numbers.Decimal`, and `numbers.Complex` provide arbitrary-size
integers, exact decimal arithmetic, and complex numbers. The module also exports
`factorial` and the decimal rounding modes. [Numbers Module](/manual/numbers)

## Math

Every argument is exactly `float64`. The module performs no implicit numeric
conversion. [Math Module](/manual/math) has the full IEEE-754, domain,
evaluation-order, diagnostic, and backend rules.

| API | Signature | Behavior |
| --- | --- | --- |
| `math.pi` | `float64` constant | Nearest binary64 value to pi, bits `0x400921fb54442d18`. |
| `math.e` | `float64` constant | Nearest binary64 value to Euler's number, bits `0x4005bf0a8b145769`. |
| `math.inf` | `float64` constant | Positive infinity, bits `0x7ff0000000000000`. |
| `math.nan` | `float64` constant | Canonical quiet NaN, bits `0x7ff8000000000000`. |
| `math.floor` | `floor(value: float64) -> int64` | Greatest integer less than or equal to `value`. Checked against the `int64` range. |
| `math.ceil` | `ceil(value: float64) -> int64` | Least integer greater than or equal to `value`. Checked against the `int64` range. |
| `math.trunc` | `trunc(value: float64) -> int64` | Truncates toward zero. Checked against the `int64` range. |
| `math.pow` | `pow(base: float64, exponent: float64) -> float64` | Binary64 exponentiation. The Math Module page specifies its identity, domain, and overflow cases. |
| `math.exp` | `exp(value: float64) -> float64` | Base-e exponential. |
| `math.log` | `log(value: float64) -> float64` | Natural logarithm. |
| `math.log2` | `log2(value: float64) -> float64` | Base-2 logarithm. |
| `math.log10` | `log10(value: float64) -> float64` | Base-10 logarithm. |
| `math.sin` | `sin(value: float64) -> float64` | Sine in radians. |
| `math.cos` | `cos(value: float64) -> float64` | Cosine in radians. |
| `math.tan` | `tan(value: float64) -> float64` | Tangent in radians. |
| `math.tau` | `float64` constant | Nearest binary64 value to 2 pi. |
| `math.asin`, `math.acos`, `math.atan` | `(value: float64) -> float64` | Inverse sine, cosine, and tangent, in radians. `asin` and `acos` trap with `AU4001` outside `[-1, 1]`. |
| `math.atan2` | `atan2(y: float64, x: float64) -> float64` | The angle of the point `(x, y)` in `[-pi, pi]`. |
| `math.sinh`, `math.cosh`, `math.tanh` | `(value: float64) -> float64` | Hyperbolic functions. |
| `math.asinh`, `math.acosh`, `math.atanh` | `(value: float64) -> float64` | Inverse hyperbolic functions. |
| `math.sqrt`, `math.cbrt` | `(value: float64) -> float64` | Square and cube root. `sqrt` of a negative value traps with `AU4001`. |
| `math.hypot` | `hypot(x: float64, y: float64) -> float64` | Length of the vector `(x, y)`. |
| `math.expm1`, `math.log1p` | `(value: float64) -> float64` | `exp(value) - 1` and `log(1 + value)`, accurate near zero. |
| `math.copysign` | `copysign(magnitude: float64, sign: float64) -> float64` | `magnitude` with the sign of `sign`. |
| `math.degrees`, `math.radians` | `(value: float64) -> float64` | Angle conversion. |
| `math.is_nan`, `math.is_inf`, `math.is_finite` | `(value: float64) -> bool` | Classification of a value. |
| `math.gcd`, `math.lcm` | `(left: int64, right: int64) -> int64` | Greatest common divisor and least common multiple, never negative. |
| `math.isqrt` | `isqrt(value: int64) -> int64` | Integer square root, rounded down. |
| `math.factorial` | `factorial(value: int64) -> int64` | Exact factorial. Traps with `AU4002` above `factorial(20)`. |
| `math.comb`, `math.perm` | `(count: int64, chosen: int64) -> int64` | Exact combinations and arrangements. |

A fixed-width integer supports `rotate_left(count)`, `rotate_right(count)`, `count_ones()`, `leading_zeros()`, `trailing_zeros()` and `swap_bytes()`. Counts return `int64`. Rotations and byte swaps return the receiver type.

## Memory

[Memory Module](/manual/mem) has the rules for alignment, ordering,
allocation, and undefined behavior. Importing `mem` needs `allow_ffi = true`. `N` is 8, 16,
32 or 64 for unsigned plain, volatile and atomic access.

| API | Signature | Contract |
| --- | --- | --- |
| `mem.address_of` | `address_of(place) -> ptr[T]` | Address of writable module storage, a fixed-array element or a C field. |
| `ptr[T]` methods | `read()`, `write(value)`, `volatile_read()`, `volatile_write(value)`, `offset(count)` | Access a typed value or step by a signed count of elements. |
| C layout | `mem.size_of(T)`, `mem.align_of(T)`, `mem.offset_of(T, field)` | Compile-time size, alignment and member byte offset. |
| Signed and floating-point access | `mem.read_intN`, `mem.read_floatN` and matching write and volatile forms | Signed widths are 8 through 64. Floating widths are 32 and 64. |
| `mem.in_uintN`, `mem.out_uintN` | `in_uintN(port: uint16) -> uintN`, `out_uintN(port: uint16, value: uintN) -> None` | x86-64 port transfer for N = 8, 16 or 32. |
| `mem.read_msr`, `mem.write_msr` | `read_msr(index: uint32) -> uint64`, `write_msr(index: uint32, value: uint64) -> None` | x86-64 model-specific register access. |
| Named control and system registers | `read_<name>() -> uint64`, `write_<name>(value: uint64) -> None` | [Register names and access directions by target](/manual/mem). |
| Interrupt control and wait | `enable_interrupts() -> None`, `disable_interrupts() -> None`, `halt() -> None` | Change the interrupt mask or wait for a wakeup. |
| `mem.read_uintN` | `read_uintN(address: uint64) -> uintN` | The integer at `address`, at any alignment. |
| `mem.write_uintN` | `write_uintN(address: uint64, value: uintN) -> None` | Stores `value` at `address`, at any alignment. |
| `mem.volatile_read_uintN` | `volatile_read_uintN(address: uint64) -> uintN` | One read the compiler never merges or drops. |
| `mem.volatile_write_uintN` | `volatile_write_uintN(address: uint64, value: uintN) -> None` | One write the compiler never merges or drops. |
| `mem.atomic_load_uintN` | `atomic_load_uintN(address: uint64, order="seq_cst") -> uintN` | The value of the cell. |
| `mem.atomic_store_uintN` | `atomic_store_uintN(address: uint64, value: uintN, order="seq_cst") -> None` | Stores `value` in the cell. |
| `mem.atomic_swap_uintN` | `atomic_swap_uintN(address: uint64, value: uintN, order="seq_cst") -> uintN` | Stores `value` and returns the previous value. |
| `mem.atomic_add_uintN` | `atomic_add_uintN(address: uint64, value: uintN, order="seq_cst") -> uintN` | Adds `value`, wrapping, and returns the previous value. |
| `mem.atomic_compare_exchange_uintN` | `atomic_compare_exchange_uintN(address: uint64, expected: uintN, replacement: uintN, order="seq_cst", failure_order=…) -> uintN` | Stores `replacement` if the cell holds `expected`, and returns the previous value. |
| `mem.fence` | `fence(order="seq_cst") -> None` | Orders earlier memory accesses before later ones. |
| `mem.alloc` | `alloc(size: uint64, align: uint64) -> uint64` | The address of a new block, or 0 when the memory is not there. |
| `mem.free` | `free(address: uint64, size: uint64, align: uint64) -> None` | Gives the block back. Takes the size and alignment it was made with. |
| `mem.realloc` | `realloc(address: uint64, old_size: uint64, align: uint64, new_size: uint64) -> uint64` | The block at its new size with its bytes kept, or 0 with the block unchanged. |
| `mem.heap_add_region` | `heap_add_region(start: uint64, size: uint64) -> None` | Gives a freestanding program's allocator a region of memory. Does nothing in a hosted program. |
| `mem.heap_free_bytes` | `heap_free_bytes() -> uint64` | The bytes of a freestanding program's regions that no block holds. 0 in a hosted program. |

## Randomness

[Randomness Module](/manual/randomness) specifies the xoshiro256** algorithm,
the seed-42 vectors, ownership, the secure-source boundary, and diagnostics.

| API | Signature | Behavior |
| --- | --- | --- |
| `random.Rng` | `Rng(seed: int64) -> random.Rng` | Creates a move-only deterministic stream. The seed's exact two's-complement bit pattern selects the stream. |
| `random.Rng.next_int` | `next_int(lo: int64, hi: int64) -> int64` | Uniform integer in the half-open range `[lo, hi)`. Needs a mutable receiver. |
| `random.Rng.next_float` | `next_float() -> float64` | Uniform 53-bit binary64 value in `[0.0, 1.0)`. Needs a mutable receiver. |
| `random.Rng.shuffle` | `shuffle[T](values: mut list[T]) -> None` | Shuffles in place with descending Fisher-Yates. Needs a mutable receiver and a mutable list. |
| `random.secure_int` | `secure_int(lo: int64, hi: int64) -> int64` | Uniform half-open integer from the operating system's secure source. Has no deterministic fallback. |
| `random.secure_bytes` | `secure_bytes(n: int64) -> list[uint8]` | Returns exactly `n` secure bytes from the operating system for `0 <= n <= 2147483647`. Zero skips the entropy read. A larger count traps with `AU4005` before allocating. |

`random.Rng` has no public clone route. `AU3007` rejects the clone-producing
collection and task APIs on this page when the value they produce contains, or
may contain, an `Rng`. That includes an `Rng` inside a user-defined wrapper.

Cloning an allowed Task or Queue handle copies only the handle. `AU3008`
rejects `random.Rng` as a task result or a Queue payload. A Task with a
non-repeatable result is not copyable.

Moves, collection removals, and in-place shuffles within one owning task move
or reorder values. None of them duplicates generator state.

Generic clone-producing calls infer clone-safety obligations and check them
after specialization. The obligation carries through generic callers and
module imports.

## Bytes, Text Codecs, And SHA-256

[Bytes, Text Codecs, And SHA-256](/manual/bytes) covers exact UTF-8
preservation, the strict policy for malformed input, error offsets, ownership,
up-front output size checks, the cryptographic scope of SHA-256, and message
authentication with HMAC-SHA256.

| API | Signature | Behavior |
| --- | --- | --- |
| `str.to_bytes` | `to_bytes() -> list[uint8]` | Exact UTF-8 bytes. Reads a shared receiver and returns a fresh list. |
| `str.from_bytes` | `from_bytes(bytes: list[uint8]) -> Result[str, bytes.Error]` | Strict UTF-8 with no replacement decoding. |
| `bytes.hex_encode` | `hex_encode(value: list[uint8]) -> str` | Two lowercase ASCII digits per byte. |
| `bytes.hex_decode` | `hex_decode(text: str) -> Result[list[uint8], bytes.Error]` | Accepts ASCII hex in mixed case. Rejects prefixes, separators, and whitespace. |
| `bytes.base64_encode` | `base64_encode(value: list[uint8]) -> str` | RFC 4648 standard alphabet with canonical padding. |
| `bytes.base64_decode` | `base64_decode(text: str) -> Result[list[uint8], bytes.Error]` | Strict decode of canonical standard-alphabet input. |
| `bytes.sha256` | `sha256(value: list[uint8]) -> list[uint8]` | Fresh raw 32-byte FIPS 180-4 digest. |
| `bytes.sha256_string` | `sha256_string(text: str) -> list[uint8]` | SHA-256 of the text's exact UTF-8 bytes. |
| `bytes.hmac_sha256` | `hmac_sha256(key: list[uint8], message: list[uint8]) -> list[uint8]` | Fresh raw 32-byte RFC 2104 HMAC with SHA-256. The key may have any length. |
| `bytes.constant_time_eq` | `constant_time_eq(left: list[uint8], right: list[uint8]) -> bool` | Byte equality in time that does not depend on where the lists differ. Use it to compare signatures. |
| `bytes.encode` | `encode(text: str, encoding: str) -> Result[list[uint8], bytes.EncodingError]` | The text in a named encoding: UTF-8, UTF-16, UTF-32, Latin-1, ASCII, or Windows-1252. |
| `bytes.decode` | `decode(value: list[uint8], encoding: str) -> Result[str, bytes.EncodingError]` | Strict decoding from a named encoding, with the offset of the first invalid byte on failure. |
| `bytes.starts_with` | `starts_with(value: list[uint8], prefix: list[uint8]) -> bool` | Tests for a byte prefix. An empty `prefix` matches. |
| `bytes.ends_with` | `ends_with(value: list[uint8], suffix: list[uint8]) -> bool` | Tests for a byte suffix. An empty `suffix` matches. |
| `bytes.find` | `find(value: list[uint8], needle: list[uint8]) -> int64 \| None` | Byte index of the first occurrence of `needle`. Returns `None` when it is absent. An empty `needle` returns `0`. |

Every input above uses shared access and stays usable after the call. An
`encoding` argument is reserved but not implemented. Expanded output that
cannot be represented or allocated traps with `AU4005`. Malformed data returns
`bytes.Error`.

## Crypto

[Crypto Module](/manual/crypto) lists the byte lengths and errors.

| API | Behavior |
| --- | --- |
| `crypto.secure_bytes(n)` | Returns `n` operating system random bytes. |
| `crypto.sha224`, `sha256`, `sha384`, `sha512`, `sha3_256`, `sha3_512`, `blake3` | Hash a byte list. Prefix a SHA function with `hmac_` to authenticate with a key. |
| `crypto.constant_time_eq(left, right)` | Compares two byte lists. |
| `crypto.aes256_gcm_encrypt`, `aes256_gcm_decrypt`, `chacha20_poly1305_encrypt`, `chacha20_poly1305_decrypt` | Authenticate data with a key, nonce and associated data. |
| `crypto.ed25519_generate`, `ed25519_public_key`, `ed25519_sign`, `ed25519_verify` | Generate a seed, derive a public key, sign and verify. |
| `crypto.hkdf_sha256`, `argon2id`, `pbkdf2_sha256` | Derive keys or hash passwords. |

## SIMD

[SIMD Module](/manual/simd) covers the lane classes, exact results, and how
loads and stores work in a counted loop. `V` is one of `simd.F64x2`,
`simd.F64x4`, `simd.F32x4`, `simd.F32x8`, `simd.I64x2`, and `simd.I64x4`,
and `E` is its element type.

| API | Signature | Behavior |
| --- | --- | --- |
| `V.splat` | `splat(value: E) -> V` | Every lane holds `value`. |
| `V.load` | `load(values: list[E], at: int64) -> V` | Reads one element for each lane from index `at`. An index outside the list traps with `AU4003`. |
| `V.store` | `store(self, values: mut list[E], at: int64)` | Writes one element for each lane from index `at`. An index outside the list traps with `AU4003`. |
| `V` operators | `+`, `-`, `*`, unary `-`, and `/` on float lanes | The operation in each lane. Division by a zero lane gives infinity or NaN. An `int64` lane that overflows traps with `AU4002`. |
| `V.min`, `V.max` | `min(self, other: V) -> V` | The lesser or greater lane, `other` when the comparison is false. |
| `V.abs`, `V.sqrt` | `abs(self) -> V` | The absolute value or square root of each lane. `sqrt` is on float lanes only. |
| `V.mul_add` | `mul_add(self, factor: V, addend: V) -> V` | `self * factor + addend` in each lane, rounded twice. Float lanes only. |
| `V.sum` | `sum(self) -> E` | The lanes added in pairs. |
| `V.to_list` | `to_list(self) -> list[E]` | The lanes as a new list. |


## Tensors

[Tensor Module](/manual/tensors) covers devices, dtypes, when work runs,
and how results compare across devices. `E` is the element type.

| API | Signature |
| --- | --- |
| `tensor.Device.cpu` | `cpu() -> Device` |
| `tensor.Device.metal` | `metal() -> Device \| None` |
| `tensor.Device.default` | `default() -> Device` |
| `tensor.Tensor[E].from_array` | `from_array(values: Array[E], device: Device) -> Tensor[E]` |
| `tensor.Tensor[E].full` | `full(shape: list[int64], value: E, device: Device) -> Tensor[E]` |
| `tensor.Tensor[E].dtype` | `dtype(self) -> str` |
| `tensor.Tensor[E].device` | `device(self) -> Device` |
| `tensor.Tensor[E].zeros` | `zeros(shape: list[int64], device: Device) -> Tensor[E]` |
| `to_array` | `to_array(self) -> Array[E]` |
| `item` | `item(self) -> E` |
| `scalar` | `scalar(self, value: E) -> Tensor[E]` |
| `to` | `to(self, device: Device) -> Tensor[E]` |
| `eval` | `eval(self) -> None` |
| `tensor.choose` | `choose(mask: Tensor[bool], when_true: Tensor[T], when_false: Tensor[T]) -> Tensor[T]` |

Operators `+`, `-`, `*`, `/`, and unary `-` take tensors of one dtype.
The elementwise members, comparisons, reductions, `matmul`, and shape
members have the names of the matching `Array` members.

## Gzip

[Gzip Module](/manual/gzip) covers levels, multi-member streams, the output
limit, and the error variants.

| API | Signature | Behavior |
| --- | --- | --- |
| `gzip.compress` | `compress(data: list[uint8], level: int64 = 6) -> list[uint8]` | One gzip member at `level` 0 to 9. A level out of range traps with `AU4001`. |
| `gzip.decompress` | `decompress(data: list[uint8], max_bytes: int64 = 268435456) -> Result[list[uint8], gzip.Error]` | Decompresses every member and checks each trailer. Returns `gzip.Error.OutputTooLarge` when the data would pass `max_bytes`, and `gzip.Error.InvalidData` for malformed input. |

## Zstandard

[Zstandard Module](/manual/zstd) covers file streams and output limits.

| API | Signature | Behavior |
| --- | --- | --- |
| `zstd.compress` | `compress(data: list[uint8], level: int64 = 3) -> list[uint8]` | Encodes one frame at level 1 to 19. |
| `zstd.decompress` | `decompress(data: list[uint8], max_bytes: int64 = 268435456) -> Result[list[uint8], zstd.Error]` | Decodes all frames under one limit. |
| `zstd.open` | `open(path: str, max_bytes: int64 = 268435456) -> Result[zstd.Reader, zstd.Error]` | Opens a bounded decoder. |
| `zstd.Reader.read_chunk` | `read_chunk(mut self, max_bytes: int64 = 65536) -> Result[list[uint8] \| None, zstd.Error]` | Returns a chunk or `None` at end of stream. |
| `zstd.Reader.close` | `close(mut self) -> None` | Releases the file. |
| `zstd.create` | `create(path: str, level: int64 = 3) -> Result[zstd.Writer, zstd.Error]` | Creates or truncates a file. |
| `zstd.Writer.write` | `write(mut self, data: list[uint8]) -> Result[None, zstd.Error]` | Adds data to the frame. |
| `zstd.Writer.finish` | `finish(mut self) -> Result[None, zstd.Error]` | Ends the frame and flushes the file. |
| `zstd.Writer.close` | `close(mut self) -> None` | Closes without completing the frame. |

## Image

[Image Module](/manual/image) covers the pixel layout, what each format
reads and writes, the pixel limit, the `Image` members, and the error
variants.

| API | Signature | Behavior |
| --- | --- | --- |
| `image.read` | `read(file_path: str) -> Result[Image, image.Error]` | Decodes a PNG, JPEG, PPM, GIF, WebP, or BMP file. The format comes from the file's first bytes. |
| `image.decode` | `decode(data: list[uint8]) -> Result[Image, image.Error]` | Decodes an image of at most 268,435,456 pixels. For a GIF, decodes the first composited frame. |
| `image.decode_up_to` | `decode_up_to(data: list[uint8], max_pixels: int64) -> Result[Image, image.Error]` | Returns `image.Error.TooLarge` before decoding when the header names more than `max_pixels` pixels. |
| `image.decode_gif_frames` | `decode_gif_frames(data: list[uint8]) -> Result[list[image.Frame], image.Error]` | Decodes and composites all frames of an animated GIF, up to 268,435,456 total pixels and 1,024 frames. |
| `image.decode_gif_frames_up_to` | `decode_gif_frames_up_to(data: list[uint8], max_pixels: int64, max_frames: int64 = 1024) -> Result[list[image.Frame], image.Error]` | Decodes animated GIF frames with caller-supplied total pixel and frame caps. |
| `image.read_gif_frames` | `read_gif_frames(file_path: str) -> Result[list[image.Frame], image.Error]` | Reads and decodes all composited frames of a GIF file. |
| `image.info` | `info(data: list[uint8]) -> Result[image.Info, image.Error]` | The format, width, height, and channel count from the header. |
| `image.write` | `write(file_path: str, picture: Image) -> Result[None, image.Error]` | Writes the format the extension names: `png`; `jpg` or `jpeg`; `ppm`, `pgm`, or `pnm`; `bmp`. |
| `image.write_as` | `write_as(file_path: str, picture: Image, format: Format) -> Result[None, image.Error]` | Writes `format` whatever the name. `Format.Gif` and `Format.Webp` return `image.Error.Unsupported`. |
| `image.encode` | `encode(picture: Image, format: Format) -> Result[list[uint8], image.Error]` | The file's bytes at PNG level 6, JPEG quality 90, PPM, or BMP. `Format.Gif` and `Format.Webp` return `image.Error.Unsupported`. |
| `image.encode_png` | `encode_png(picture: Image, level: int64 = 6) -> Result[list[uint8], image.Error]` | A PNG file at `level` 0 to 9. A level out of range traps with `AU4001`. |
| `image.encode_jpeg` | `encode_jpeg(picture: Image, quality: int64 = 90) -> Result[list[uint8], image.Error]` | A JPEG file at `quality` 1 to 100. An image with alpha is `image.Error.Unsupported`. |
| `image.encode_ppm` | `encode_ppm(picture: Image) -> Result[list[uint8], image.Error]` | A binary PGM or PPM file. An image with alpha is `image.Error.Unsupported`. |
| `image.encode_bmp` | `encode_bmp(picture: Image) -> Result[list[uint8], image.Error]` | A 24-bit BGR BMP for 1 or 3 channels, or a 32-bit BGRA BMP for 2 or 4 channels. |
| `image.format_of` | `format_of(file_path: str) -> Format \| None` | The format an extension names (`png`, `jpg`, `jpeg`, `ppm`, `pgm`, `pnm`, `gif`, `webp`, `bmp`), in any letter case. |

`image.Image` has the public fields `width`, `height`, `channels`, and
`pixels: list[uint8]`. Its members are `Image.new`, `Image.filled`, `get`,
`set`, `has_alpha`, `to_gray`, `to_gray_alpha`, `to_rgb`, `to_rgba`,
`resize`, `resize_with`, `crop`, `flip_horizontal`, `flip_vertical`,
`to_array`, `to_planes`, `Image.from_array`, and `Image.from_planes`.
`image.Frame` has the public fields `image: Image` and `delay_ms: int64`.

## Regex

[Regex Module](/manual/regex) covers the pattern syntax, positions, groups,
replacement text, and limits.

| API | Signature | Behavior |
| --- | --- | --- |
| `regex.compile` | `compile(pattern: str) -> Result[regex.Regex, regex.Error]` | Compiles a pattern. An invalid pattern returns `regex.Error.Invalid(message)`. |
| `regex.escape` | `escape(text: str) -> str` | Escapes every pattern metacharacter in `text`. |
| `Regex.is_match` | `is_match(self, text: str) -> bool` | Whether the pattern matches anywhere in `text`. |
| `Regex.count` | `count(self, text: str) -> int64` | The number of non-overlapping matches. |
| `Regex.find` | `find(self, text: str) -> regex.Match \| None` | The leftmost match, with `text`, `start`, and `end` in Unicode scalar values. |
| `Regex.find_all` | `find_all(self, text: str) -> list[str]` | The text of every match. |
| `Regex.matches` | `matches(self, text: str) -> list[regex.Match]` | Every match with its position. |
| `Regex.captures` | `captures(self, text: str) -> regex.Captures \| None` | The groups of the leftmost match, read with `get(index)`, `name(name)`, and `len()`. |
| `Regex.replace` | `replace(self, text: str, replacement: str) -> str` | Replaces the leftmost match. `$1`, `${name}`, and `$$` are expanded. |
| `Regex.replace_all` | `replace_all(self, text: str, replacement: str) -> str` | Replaces every match. |
| `Regex.split` | `split(self, text: str) -> list[str]` | The pieces of `text` between matches. |
| `Regex.pattern` | `pattern(self) -> str` | The pattern text. |


## HTTP Client

[HTTP Module](/manual/http) covers settings, body reading, server-sent
events, kept connections, redirects, compression, and limits.

Client settings also include `proxy=""`, `trust_env=true`, and `cookies=None`.

| API | Signature | Behavior |
| --- | --- | --- |
| `http.get` | `get(url: str) -> Result[http.Response, io.Error]` | Sends a GET request. |
| `http.post` | `post(url: str, body: str, headers: dict[str, str]) -> Result[http.Response, io.Error]` | Sends a POST request with a text body. |
| `http.request` | `request(method: str, url: str, body: str, headers: dict[str, str]) -> Result[http.Response, io.Error]` | Sends a request with a text body. |
| `http.request_bytes` | `request_bytes(method: str, url: str, body: list[uint8], headers: dict[str, str]) -> Result[http.Response, io.Error]` | Sends a request with a byte body. |
| `http.Client` | `Client(timeout=None, read_timeout=None, max_redirects=10, decompress=true, keep_alive=true, ca_file="")` | Request settings, with the methods `get`, `post`, `request`, and `request_bytes`. |
| `http.CookieJar` | `CookieJar()` | An empty in-memory jar. Set `Client(cookies=jar)` to store and send cookies. |
| `Client.request_file` | `request_file(method: str, url: str, file: own fs.File, headers: dict[str, str]) -> Result[http.Response, io.Error]` | Sends a streamed file body. |
| `Client.request_stream` | `request_stream(method: str, url: str, chunks: own Generator[list[uint8]], headers: dict[str, str]) -> Result[http.Response, io.Error]` | Sends byte lists as they are generated. |
| `http.idle_connections` | `idle_connections() -> int64` | The finished connections kept for reuse. |
| `http.close_idle_connections` | `close_idle_connections() -> None` | Closes every kept connection. |
| `Response.status` | `status: int64` | The status code. `reason` and `url` are the other public fields. |
| `Response.ok` | `ok(self) -> bool` | Whether the status is from 200 to 299. |
| `Response.header` | `header(self, name: str) -> str \| None` | A header value, found without regard to case. |
| `Response.header_values` | `header_values(self, name: str) -> list[str]` | Every value of a header. |
| `Response.get_all` | `get_all(self, name: str) -> list[str]` | Every matching field, in wire order. |
| `Response.headers` | `headers(self) -> dict[str, str]` | All headers, names in lower case. |
| `Response.text` | `text(mut self) -> Result[str, io.Error]` | The rest of the body as text, up to 64 MiB. `text_up_to(max_bytes)` takes another limit. |
| `Response.bytes` | `bytes(mut self) -> Result[list[uint8], io.Error]` | The rest of the body, up to 64 MiB. `bytes_up_to(max_bytes)` takes another limit. |
| `Response.read_chunk` | `read_chunk(mut self, max_bytes: int64) -> Result[list[uint8] \| None, io.Error]` | The next bytes, or `None` at the end. |
| `Response.read_line` | `read_line(mut self) -> Result[str \| None, io.Error]` | The next line, or `None` at the end. |
| `Response.read_lines` | `read_lines(mut self, max_lines: int64) -> Result[list[str], io.Error]` | The next lines. An empty list is the end. |
| `Response.read_event` | `read_event(mut self) -> Result[http.Event \| None, io.Error]` | The next server-sent event, with `event`, `data`, `id`, and `retry`. |
| `Response.close` | `close(mut self) -> None` | Releases the connection. |

## Time

[Time Module](/manual/time) covers instants and offsets, the system time
zone, RFC 3339 text, the pattern directives, and limits.

| API | Signature | Behavior |
| --- | --- | --- |
| `time.now` | `now() -> time.DateTime` | The current instant, read at UTC. |
| `time.now_local` | `now_local() -> time.DateTime` | The current instant, read at the system time zone's current offset. |
| `time.monotonic` | `monotonic() -> Duration` | A reading of a clock that never goes backward. Subtract two readings. |
| `time.utc` | `utc(year: int64, month: int64, day: int64, hour: int64 = 0, minute: int64 = 0, second: int64 = 0, nanosecond: int64 = 0) -> Result[time.DateTime, time.Error]` | Builds an instant from calendar fields at UTC. A field out of range or a date that does not exist returns `time.Error.Invalid`. |
| `time.from_unix` | `from_unix(seconds: int64, nanosecond: int64 = 0) -> Result[time.DateTime, time.Error]` | Builds an instant from Unix seconds. |
| `time.from_unix_ms` | `from_unix_ms(milliseconds: int64) -> Result[time.DateTime, time.Error]` | Builds an instant from Unix milliseconds. |
| `time.parse_rfc3339` | `parse_rfc3339(text: str) -> Result[time.DateTime, time.Error]` | Parses RFC 3339 text and keeps its offset. |
| `time.parse` | `parse(text: str, pattern: str) -> Result[time.DateTime, time.Error]` | Parses text laid out by `%` directives. |
| `DateTime` fields | `year()`, `month()`, `day()`, `date()`, `hour()`, `minute()`, `second()`, `nanosecond()`, `weekday()`, `day_of_year()`, `offset_minutes()` | Calendar fields at the value's offset. `weekday()` is 1 for Monday to 7 for Sunday. |
| `DateTime.unix` | `unix(self) -> int64`, `unix_ms(self) -> int64` | Seconds or milliseconds since 1970-01-01T00:00:00Z, rounded down. |
| `DateTime.to_utc` | `to_utc(self) -> time.DateTime` | The same instant at UTC. `to_offset(minutes)` and `to_local()` read it at another offset. |
| `DateTime.add` | `add(self, amount: Duration) -> time.DateTime`, `sub(self, amount: Duration) -> time.DateTime` | Exact arithmetic. Traps when the result leaves the years 1 to 9999. |
| `DateTime.since` | `since(self, earlier: time.DateTime) -> Duration` | The time between two instants. |
| `DateTime.is_before` | `is_before(self, other) -> bool`, `is_after(self, other) -> bool`, `same_instant(self, other) -> bool` | Compare instants, whatever their offsets. |
| `DateTime.to_rfc3339` | `to_rfc3339(self) -> str` | RFC 3339 text. `print` and f-strings show the same text. |
| `DateTime.format` | `format(self, pattern: str) -> Result[str, time.Error]` | Text laid out by `%` directives. |

## Time Zones

[Time Zones Module](/manual/tz) covers named IANA time zones, daylight saving
time disambiguation, zone abbreviations, RFC 9557 strings, and zoned parsing.

| API | Signature | Behavior |
| --- | --- | --- |
| `tz.get` | `get(name: str) -> Result[tz.TimeZone, tz.Error]` | Looks up an IANA time zone by name. Returns `tz.Error.UnknownZone` if not found. |
| `tz.local` | `local() -> Result[tz.TimeZone, tz.Error]` | Returns the system local IANA time zone. |
| `tz.utc` | `utc() -> tz.TimeZone` | Returns the UTC time zone. |
| `tz.available` | `available() -> list[str]` | Returns a sorted list of available IANA zone names. |
| `TimeZone.name` | `name(self) -> str` | Canonical IANA zone name. |
| `TimeZone.to_local` | `to_local(self, instant: time.DateTime) -> tz.ZonedDateTime` | Converts `instant` into this zone. |
| `TimeZone.resolve` | `resolve(self, year: int64, month: int64, day: int64, hour: int64 = 0, minute: int64 = 0, second: int64 = 0, nanosecond: int64 = 0, disambiguation: tz.Disambiguation = tz.Disambiguation.Strict) -> Result[tz.ZonedDateTime, tz.Error]` | Resolves local civil fields in this zone using `Strict`, `Earlier`, `Later`, or `Compatible` disambiguation. |
| `TimeZone.offset_minutes` | `offset_minutes(self, instant: time.DateTime) -> int64`, `offset_seconds(self, instant: time.DateTime) -> int64` | Offset east of UTC at `instant`. |
| `TimeZone.abbreviation` | `abbreviation(self, instant: time.DateTime) -> str`, `is_dst(self, instant: time.DateTime) -> bool` | Zone abbreviation and daylight saving status at `instant`. |
| `TimeZone.format` | `format(self, instant: time.DateTime, pattern: str) -> Result[str, tz.Error]` | Formats `instant` in this zone using all `time.format` directives plus `%Z`. |
| `TimeZone.parse` | `parse(self, text: str, pattern: str, disambiguation: tz.Disambiguation = tz.Disambiguation.Strict) -> Result[tz.ZonedDateTime, tz.Error]` | Parses local date and time text and resolves it in this zone. |
| `ZonedDateTime` | `datetime()`, `zone()`, `year()`, `month()`, `day()`, `date()`, `hour()`, `minute()`, `second()`, `nanosecond()`, `weekday()`, `day_of_year()`, `unix()`, `unix_ms()`, `offset_minutes()`, `offset_seconds()`, `abbreviation()`, `is_dst()`, `in_zone(other)`, `format(pattern)`, `to_rfc3339()`, `to_iso_string()` | Zoned instant accessors, zone conversion, and RFC 3339 or RFC 9557 formatting. |

## Collections

[Collections](/manual/collections) covers ownership and iteration. The
[`collections` module](/manual/collections#the-collections-module) exports
`Deque[T]`, `Heap[T]`, `SortedMap[K, V]` and `SortedSet[T]`.

### list[T]

| API | Signature | Behavior |
| --- | --- | --- |
| `list[T]()` | `list[T]()` | Creates an empty list. |
| `list.len` | `len() -> int64` | Number of elements. |
| `list.is_empty` | `is_empty() -> bool` | `true` when the list is empty. |
| `list.copy` | `copy() -> list[T]` | Returns independent owned storage. Requires clone-safe `T`. |
| `list.append` | `append(value: own T) -> None` | Moves `value` onto the end. |
| `list.pop` | `pop(index: int64 = -1) -> T` | Removes the element at the normalized position and moves it out. An invalid position traps. |
| `list.get` | `get(index: int64) -> Lookup[T]` | Normalizes a negative index, then returns `Lookup.Found(value)` with a clone of the element. Returns `Lookup.Missing` when the index is out of bounds. Requires clone-safe `T`. |
| `list.lookup` | `match [mut] items.lookup(index):` | Normalizes a negative index once. Runs `case Lookup.Found(item):` with a view of the element, or the `Missing` arm when the index is out of bounds. Only valid as a `match` subject. Has no clone requirement. |
| `list.set` | `set(index: int64, value: own T) -> T` | Replaces the element and moves the old one out. An invalid position traps. |
| `list.remove` | `remove(value: T) -> None` | Removes the first equal value. A missing value traps with `AU4008`. |
| `list.index` | `index(value: T) -> int64` | Returns the position of the first equal value. A missing value traps with `AU4008`. |
| `list.count` | `count(value: T) -> int64` | Number of equal elements. |
| `list.swap` | `swap(first: int64, second: int64) -> None` | Normalizes two positions and swaps them. An invalid position traps. |
| `list.extend` | `extend(other: own list[T]) -> None` | Moves the elements of `other` into the receiver. |
| `list.insert` | `insert(index: int64, value: own T) -> None` | Inserts before the position, clamped the way Python clamps it. |
| `list.clear` | `clear() -> None` | Removes all elements. |
| `list.reverse` | `reverse() -> None` | Reverses the list in place. |
| `list.sort` | `sort(reverse: bool = false) -> None` | Stable in-place sort by natural order. Requires `T: Ord`. |
| `list.sort` | `sort[K](key: def(T) -> K, reverse: bool = false) -> None` | Stable sort by key. Computes each key once before changing the list. Requires `K: Ord`. |
| `list.sort` | `sort(*, compare: def(T, T) -> int64, reverse: bool = false) -> None` | Stable sort by a comparison: negative sorts the first value first, zero ties. Decides the order before moving any element. |
| `list.map` | `map[U](f: def(T) -> U) -> list[U]` | Traverses the list eagerly through shared access into a fresh owned result. The source stays usable. |
| `list.filter` | `filter(f: def(T) -> bool) -> list[T]` | Traverses the list eagerly through shared access into a fresh owned result. The source stays usable. Requires clone-safe `T`. |
| `list.reserve` | `reserve(additional: int64) -> None` | Makes room for at least `len() + additional` elements. |
| `list[T].with_capacity` | `with_capacity(minimum: int64) -> list[T]` | Creates an empty list with at least the requested capacity. |

### Span[T]

| API | Signature | Behavior |
| --- | --- | --- |
| `Span.len` | `len() -> int64` | Length of the range. |
| `Span.index` | `index(value: T) -> int64` | Position of the first equal element in the range. Traps with `AU4008` when none is equal. |
| `Span.count` | `count(value: T) -> int64` | Number of equal elements in the range. |
| `Span.reverse` | `reverse() -> None` | Reverses the range in place. Needs a mutable span. |
| `Span.sort` | `sort(reverse: bool = false) -> None` | Stably sorts the range in place. Needs a mutable span. |
| `Span.swap` | `swap(first: int64, second: int64) -> None` | Swaps two positions of the range. Needs a mutable span. |
| `Span.fill` | `fill(value: T) -> None` | Writes `value` to every position. Needs a mutable span and a Copy `T`. |
| `Span.to_list` | `to_list() -> list[T]` | Owned copy of the range. Requires clone-safe `T`. |

### dict[K, V]

| API | Signature | Behavior |
| --- | --- | --- |
| `dict[K, V]()` | `dict[K, V]()` | Creates an empty dictionary. |
| `dict.len` | `len() -> int64` | Number of entries. |
| `dict.is_empty` | `is_empty() -> bool` | `true` when the dictionary is empty. |
| `dict.copy` | `copy() -> dict[K, V]` | Returns independent owned storage. Requires clone-safe `K` and `V`. |
| `dict.get` | `get(key: K) -> Lookup[V]` | Returns `Lookup.Found(value)` with a clone of the value, or `Lookup.Missing` when the key is absent. A stored `None` value is `Found(None)`. Requires clone-safe `V`. |
| `dict.lookup` | `match [mut] table.lookup(key):` | Runs `case Lookup.Found(value):` with a view of the value, or the `Missing` arm when the key is absent. Only valid as a `match` subject. Has no clone requirement. |
| `dict.remove` | `remove(key: K) -> Lookup[V]` | Removes the entry and moves its value into `Lookup.Found(value)`, or returns `Lookup.Missing`. Has no clone requirement. |
| `dict.keys` | `keys() -> list[K]` | Clones of the keys, in insertion order. Requires clone-safe `K`. |
| `dict.values` | `values() -> list[V]` | Clones of the values, in insertion order. Requires clone-safe `V`. |
| `dict.items` | `items() -> list[(K, V)]` | Cloned key/value tuples, in insertion order. Requires clone-safe `K` and `V`. |
| `dict.clear` | `clear() -> None` | Removes all entries. |
| `dict.update` | `update(other: own dict[K, V]) -> None` | Moves the entries of `other` into the receiver. A key that already exists keeps its position. |
| `dict.reserve` | `reserve(additional: int64) -> None` | Makes room for at least `len() + additional` entries. |
| `dict[K, V].with_capacity` | `with_capacity(minimum: int64) -> dict[K, V]` | Creates an empty dictionary with at least the requested capacity. |

### set[T]

| API | Signature | Behavior |
| --- | --- | --- |
| `set[T]()` | `set[T]()` | Creates an empty set. |
| `set.len` | `len() -> int64` | Number of unique values. |
| `set.is_empty` | `is_empty() -> bool` | `true` when the set is empty. |
| `set.copy` | `copy() -> set[T]` | Returns independent owned storage. Requires clone-safe `T`. |
| `set.add` | `add(value: own T) -> None` | Moves `value` into the set. |
| `set.remove` | `remove(value: T) -> None` | Removes an equal value. A missing value traps with `AU4008`. |
| `set.discard` | `discard(value: T) -> None` | Removes an equal value if one is present. |
| `set.union`, `left \| right` | `union(other: set[T]) -> set[T]` | A new set with the receiver's elements, then the ones only `other` has. |
| `set.intersection`, `left & right` | `intersection(other: set[T]) -> set[T]` | A new set with the receiver's elements that `other` also has. |
| `set.difference`, `left - right` | `difference(other: set[T]) -> set[T]` | A new set with the receiver's elements that `other` lacks. |
| `set.symmetric_difference`, `left ^ right` | `symmetric_difference(other: set[T]) -> set[T]` | A new set with the elements in exactly one of the two sets. |
| `set.is_subset`, `set.is_superset`, `set.is_disjoint` | `(other: set[T]) -> bool` | Whether every element of one set is in the other, or none is. |
| `set.update` | `update(other: own set[T]) -> None` | Moves the elements of `other` into the receiver. |
| `set.clear` | `clear() -> None` | Removes all values. |
| `set.reserve` | `reserve(additional: int64) -> None` | Makes room for at least `len() + additional` values. |
| `set[T].with_capacity` | `with_capacity(minimum: int64) -> set[T]` | Creates an empty set with at least the requested capacity. |

### Result[T, E]

| Name | Signature | Notes |
| --- | --- | --- |
| `Result.is_ok` | `is_ok() -> bool` | True for `Ok`. Reads through shared access. |
| `Result.is_err` | `is_err() -> bool` | True for `Err`. Reads through shared access. |
| `Result.unwrap_or` | `unwrap_or(own self, default: own T) -> T` | The `Ok` payload, or `default`. |
| `Result.map` | `map[U](own self, f: def(T) -> U) -> Result[U, E]` | Applies `f` to an `Ok` payload. |
| `Result.map_err` | `map_err[F](own self, f: def(E) -> F) -> Result[T, F]` | Applies `f` to an `Err` payload. |

## Concurrency

[Concurrency](/manual/concurrency) covers structured concurrency.

| API | Signature | Behavior |
| --- | --- | --- |
| `Queue[T]()` | `Queue[T](capacity: int32 = ...)` | Creates a queue. Supplying `capacity` makes it bounded. Requires `T: Transfer`. |
| `Queue.put` | `put(value: own T, timeout: Duration = ...) -> Result[None, SendError[T]]` | Sends a value. On failure, the error holds the unsent value. Requires `T: Transfer`. |
| `Queue.try_put` | `try_put(value: own T) -> Result[None, SendError[T]]` | Sends without waiting. Requires `T: Transfer`. |
| `Queue.get` | `get(timeout: Duration = ...) -> QueueReceive[T]` | Receives an item, or reports close, timeout, or cancellation. Does not check the payload for Transfer again. |
| `Queue.poll` | `poll(timeout: Duration = ...) -> Poll[T]` | Returns `Poll.Ready(value)`, or `Poll.Unavailable` on close, timeout, cancellation, or no item right away. |
| `Queue.get_or` | `get_or(default: own T, timeout: Duration = ...) -> T` | Returns a received value or the fallback. |
| `Queue.close` | `close() -> None` | Closes the queue and wakes any waiters. |
| `Task.result` | `result(timeout: Duration = ...) -> TaskResult[T]` | Waits for the task outcome. When `T` is non-repeatable, it consumes the observation right. |
| `Task.poll` | `poll(timeout: Duration = ...) -> Poll[T]` | Returns `Poll.Ready(value)`, or `Poll.Unavailable` on failure, timeout, cancellation, or no result right away. When `T` is non-repeatable, it consumes the observation right, even on `Unavailable`. |
| `Task.result_or` | `result_or(default: own T, timeout: Duration = ...) -> T` | Returns the value or the fallback. When `T` is non-repeatable, it consumes the observation right. |
| `TaskGroup()` | `TaskGroup()` | Creates a task group resource. Valid only as a `with` item. |
| `TaskGroup.start` | `start(function, own ...) -> Task[T]` | Every capture and the result must be `Transfer`. The target may be inferred or explicit, as `function[Types]` or `Type.associated_method[Types]`. The child runs on the guarded 768 KiB default stack. |
| `TaskGroup.start_soon` | `start_soon(function, own ...) -> None` | Same Transfer and target rules as `start`, without returning a handle. |
| `TaskGroup.start_with_stack` | `start_with_stack(bytes: int64, function, own ...) -> Task[T]` | Same Transfer and target rules as `start`, with an explicit guarded stack request of 256 KiB..64 MiB. |
| `TaskGroup.start_soon_with_stack` | `start_soon_with_stack(bytes: int64, function, own ...) -> None` | Same rules and stack range as `start_with_stack`, without keeping a handle. |
| `TaskGroup.cancel` | `cancel() -> None` | Signals cancellation to the group's children. |

The two stack-size methods are provisional. Their 256 KiB minimum is for tasks
whose shallow stack use you have measured. It is not the default.

### Shared State

| Type | Operations |
| --- | --- |
| `sync.Mutex[T]` | `lock`, `replace`, `set`, `is_poisoned` |
| `sync.AtomicInt` | `load`, `store`, `add`, `swap`, `compare_and_set` |
| `sync.AtomicBool` | `load`, `store`, `swap`, `compare_and_set` |
| `sync.Map[K, V]` | `get`, `set`, `remove`, `contains`, `len`, `clear`, `snapshot` |

Copying one of these handles lets another task reach the same state.
The [Sync Module](/manual/sync) lists signatures and locking rules.

## I/O And Filesystem

[I/O Module](/manual/io) covers input and output on the standard streams.
[Filesystem Module](/manual/filesystem) covers files and directories.

| API | Signature | Behavior |
| --- | --- | --- |
| `io.write` | `write(text: str) -> Result[None, io.Error]` | Writes text without a newline. |
| `io.flush` | `flush() -> Result[None, io.Error]` | Flushes standard output. |
| `io.read_line` | `read_line() -> Result[str \| None, io.Error]` | Reads one line as strict UTF-8, without the trailing LF or CRLF. Returns `Ok(None)` only at a clean end of file. |
| `fs.exists` | `exists(path: str) -> bool` | Checks whether the path exists. |
| `fs.read_to_string` | `read_to_string(path: str) -> Result[str, io.Error]` | Reads UTF-8 text, capped at 256 MiB. |
| `fs.read_bytes` | `read_bytes(path: str) -> Result[list[uint8], io.Error]` | Reads bytes, capped at 256 MiB. |
| `fs.write_string` | `write_string(path: str, text: str) -> Result[None, io.Error]` | Creates or replaces a text file. |
| `fs.write_bytes` | `write_bytes(path: str, bytes: list[uint8]) -> Result[None, io.Error]` | Creates or replaces a byte file. |
| `fs.append_string` | `append_string(path: str, text: str) -> Result[None, io.Error]` | Appends text. |
| `fs.append_bytes` | `append_bytes(path: str, bytes: list[uint8]) -> Result[None, io.Error]` | Appends bytes. |
| `fs.create_dir` | `create_dir(path: str) -> Result[None, io.Error]` | Creates one directory. |
| `fs.read_dir` | `read_dir(path: str) -> Result[list[str], io.Error]` | Returns the sorted names of the immediate entries. Host paths are decoded lossily. |
| `fs.remove_file` | `remove_file(path: str) -> Result[None, io.Error]` | Removes a file. |
| `fs.rename` | `rename(source: str, target: str) -> Result[None, io.Error]` | Renames or moves a path, replacing an existing target file. |
| `fs.open` | `open(path: str) -> Result[fs.File, io.Error]` | Opens a file for reading. |
| `fs.create` | `create(path: str) -> Result[fs.File, io.Error]` | Creates or truncates a file for writing. |
| `fs.append` | `append(path: str) -> Result[fs.File, io.Error]` | Opens a file for appending and creates it if needed. |
| `fs.File.read_all` | `read_all() -> Result[str, io.Error]` | Reads the rest of the file as strict UTF-8 text, capped at 256 MiB. |
| `fs.File.read_bytes` | `read_bytes() -> Result[list[uint8], io.Error]` | Reads the remaining bytes, capped at 256 MiB. |
| `fs.File.read_line` | `read_line() -> Result[str \| None, io.Error]` | Reads the next line as strict UTF-8 without its LF or CRLF. `None` at the end of the file. |
| `fs.File.read_lines` | `read_lines(max_lines: int64) -> Result[list[str], io.Error]` | Reads the next `max_lines` lines (1 to 1,048,576), or the fewer that remain. An empty list at the end of the file. |
| `fs.File.read_chunk` | `read_chunk(max_bytes: int64) -> Result[list[uint8] \| None, io.Error]` | Reads the next `max_bytes` bytes (1 to 256 MiB), or the fewer that remain. `None` at the end of the file. |
| `fs.File.write_all` | `write_all(text: str) -> Result[None, io.Error]` | Writes all of the text. |
| `fs.File.write_bytes` | `write_bytes(bytes: list[uint8]) -> Result[None, io.Error]` | Writes all of the bytes. |
| `fs.File.flush` | `flush() -> Result[None, io.Error]` | Flushes pending writes. |
| `fs.File.sync` | `sync() -> Result[None, io.Error]` | Flushes pending writes and waits until they reach storage (`fsync`). |
| `fs.File.seek` | `seek(offset: int64) -> Result[int64, io.Error]` | Moves to `offset` bytes from the start; returns the new position. |
| `fs.File.seek_relative` | `seek_relative(offset: int64) -> Result[int64, io.Error]` | Moves by `offset` bytes from the current position; returns the new position. |
| `fs.File.seek_from_end` | `seek_from_end(offset: int64) -> Result[int64, io.Error]` | Moves to `offset` bytes from the end; returns the new position. |
| `fs.File.tell` | `tell() -> Result[int64, io.Error]` | The current position, in bytes from the start. |
| `fs.File.truncate` | `truncate(size: int64) -> Result[None, io.Error]` | Sets the file length to `size` bytes; the position does not move. |
| `fs.File.close` | `close() -> None` | Closes the handle. |
| `fs.truncate` | `truncate(path: str, size: int64) -> Result[None, io.Error]` | Resizes an existing file to `size` bytes. |
| `fs.metadata` | `metadata(path: str) -> Result[fs.Metadata, io.Error]` | Reads metadata, following symlinks. |
| `fs.symlink_metadata` | `symlink_metadata(path: str) -> Result[fs.Metadata, io.Error]` | Reads metadata without following symlinks. |
| `fs.permissions` | `permissions(path: str) -> Result[fs.Permissions, io.Error]` | Reads permissions for `path`. |
| `fs.set_permissions` | `set_permissions(path: str, perms: fs.Permissions) -> Result[None, io.Error]` | Updates permissions for `path`. |
| `fs.create_dir_all` | `create_dir_all(path: str) -> Result[None, io.Error]` | Creates a directory and any missing parents. |
| `fs.remove_dir` | `remove_dir(path: str) -> Result[None, io.Error]` | Removes one empty directory. |
| `fs.remove_dir_all` | `remove_dir_all(path: str) -> Result[None, io.Error]` | Removes a directory tree without following symlinks. |
| `fs.copy_file` | `copy_file(source: str, target: str) -> Result[int64, io.Error]` | Copies one file and returns its byte count. |
| `fs.copy_dir` | `copy_dir(source: str, target: str, follow_symlinks: bool = false) -> Result[None, io.Error]` | Recursively copies a directory tree. |
| `fs.walk` | `walk(root: str, follow_symlinks: bool = false, max_depth: int64 = -1) -> Result[list[fs.WalkEntry], io.Error]` | Walks descendants in sorted pre-order. |
| `fs.mmap_read` | `mmap_read(path: str) -> Result[fs.Mmap, io.Error]` | Opens a read-only memory-mapped file handle. |
| `fs.mmap_write` | `mmap_write(path: str) -> Result[fs.MmapMut, io.Error]` | Opens a read-write memory-mapped file handle. |
| `fs.Mmap[a:b]` | `view part = map[a:b]` -> `Span[uint8]` | Lends the mapped bytes of an `fs.Mmap` or `fs.MmapMut` as a shared span without copying. A `Span[uint8]` parameter takes `map[a:b]` or `map` directly. |
| `fs.watch` | `watch(path: str, recursive: bool = false) -> Result[fs.Watcher, io.Error]` | Watches a path for filesystem events. |
| `fs.watch` with a queue limit | `watch(path: str, recursive: bool = false, capacity: int64 = 65536) -> Result[fs.Watcher, io.Error]` | Sets the queue capacity. [Rescan on `Overflow`](/manual/filesystem#file-watching). |

## Control-Plane Modules

[Control-Plane Modules](/manual/control-plane) documents these modules.

| API | Signature |
| --- | --- |
| `sys.args` | `args() -> list[str]` |
| `sys.env` | `env(name: str) -> str \| None` |
| `sys.current_dir` | `current_dir() -> Result[str, io.Error]` |
| `sys.unix_time_ms` | `unix_time_ms() -> int64` |
| `sys.monotonic_time_ms` | `monotonic_time_ms() -> int64` |
| `path.join` | `join(base: str, child: str) -> str` |
| `path.parent` | `parent(path: str) -> str \| None` |
| `path.file_name` | `file_name(path: str) -> str \| None` |
| `path.extension` | `extension(path: str) -> str \| None` |
| `path.is_absolute` | `is_absolute(path: str) -> bool` |
| `csv.max_record_bytes` | `max_record_bytes() -> int64` |
| `csv.parse` | `parse(text: str, dialect: csv.Dialect \| None = None) -> Result[list[list[str]], csv.Error]` |
| `csv.stringify` | `stringify(rows: list[list[str]], dialect: csv.Dialect \| None = None) -> Result[str, csv.Error]` |
| `csv.reader` | `reader(file: own fs.File, dialect: csv.Dialect \| None = None) -> Result[csv.Reader, csv.Error]` |
| `csv.write_row` | `write_row(file: mut fs.File, row: list[str], dialect: csv.Dialect \| None = None) -> Result[None, csv.Error]` |
| `csv.Reader` | `read_row`, `read_header`, and `read_dict`. See [CSV Module](/manual/csv). |
| `yaml.load` / `yaml.dump` | Read or write one `json.Value` document. See [YAML Module](/manual/yaml). |
| `yaml.load_all` / `yaml.dump_all` | Read or write an ordered document stream. See [YAML Module](/manual/yaml). |
| `xml.reader` | `reader(file: own fs.File) -> xml.Reader` |
| `xml.Reader.next` | `next(mut self) -> Result[xml.Event \| None, xml.Error]` |
| `xml.parse` / `xml.dumps` | Read or write an XML element tree. See [XML Module](/manual/xml). |
| `xml.find` | `find(element: xml.Element, path: list[str]) -> xml.Element \| None` |
| `toml.parse` | `parse(text: str) -> Result[dict[str, toml.Value], str]` |
| `toml.dumps` | `dumps(value: dict[str, toml.Value]) -> Result[str, str]` |
| `json.parse` | `parse(text: str) -> Result[json.Value, json.Error]` |
| `json.dumps` | `dumps(value: json.Value, indent: int64 \| None = None) -> str` |
| `json.is_null` | `is_null(value: json.Value) -> bool` |
| `json.as_bool` | `as_bool(value: json.Value) -> bool \| None` |
| `json.as_int` | `as_int(value: json.Value) -> int64 \| None` |
| `json.as_float` | `as_float(value: json.Value) -> float64 \| None` |
| `json.into_string` | `into_string(value: own json.Value) -> str \| None` |
| `json.into_array` | `into_array(value: own json.Value) -> list[json.Value] \| None` |
| `json.into_object` | `into_object(value: own json.Value) -> dict[str, json.Value] \| None` |
| `json.is_valid` / `toml.is_valid` | `is_valid(text: str) -> bool` |
| `json.stringify_map` / `toml.stringify_map` | `stringify_map(value: dict[str, str]) -> Result[str, str]` |
| `json.parse_string_map` / `toml.parse_string_map` | `parse_string_map(text: str) -> Result[dict[str, str], str]` |
| `log.debug/info/warn/error` | `(message: str, fields: dict[str, str]) -> None` |
| `trace.event` | `(name: str, fields: dict[str, str]) -> None` |
| `metrics.increment` | `(name: str, value: int64) -> None` |
| `metrics.get` | `(name: str) -> int64` |
| `metrics.reset` | `() -> None` |
| `control.recover` | `recover(function, arguments...) -> Result[T, control.Trap]` |
| `control.Trap` | `code`, `message`, `path`, `line`, `column`, `frames` and `describe()`. See [Recovering From Traps](/manual/failure-recovery). |
| `control.budget` | `budget(time: Duration, function, arguments...) -> Result[T, control.Trap]` |
| `control.retry` | `retry[T, E](worker: def() -> Result[T, E], max_attempts: int32 = 3, initial_backoff: Duration = 0ms) -> Result[T, E]` |

Metrics are process-global `int64` counters. A missing name reads as zero.
Overflow is a runtime diagnostic.

Dynamic JSON object dumps and bounded JSON and TOML string maps serialize keys
in sorted order. The [JSON Module](/manual/json) page and the control-plane
chapter give the exact rules for values, limits, host strings and paths, and
telemetry records.

`control.retry` validates its arguments before it calls the worker. It needs
at least one attempt and a backoff that is non-negative and representable on
the host. It then:

- runs the first attempt immediately
- retries every `Err`, doubling the delay each time
- skips sleeps of zero
- returns the exact last `Err`
- does no sleep or multiplication after the final attempt

Worker traps, backoff overflow, and cancellation of the current task
propagate.

## Network Constructors And HTTP Client Helpers

[Network Module](/manual/network) covers behavior and examples.

| API | Signature |
| --- | --- |
| `net.connect` | `connect(address: str) -> Result[net.TcpStream, io.Error]` |
| `net.connect_timeout` | `connect_timeout(address: str, timeout: Duration) -> Result[net.TcpStream, io.Error]` |
| `net.listen` | `listen(address: str) -> Result[net.TcpListener, io.Error]` |
| `net.udp_bind` | `udp_bind(address: str) -> Result[net.UdpSocket, io.Error]` |
| `net.http_listen` | `http_listen(address: str) -> Result[net.HttpListener, io.Error]` |
| `net.websocket_listen` | `websocket_listen(address: str) -> Result[net.WebSocketListener, io.Error]` |
| `net.websocket_connect` | `websocket_connect(url: str) -> Result[net.WebSocket, io.Error]` |
| `net.websocket_connect_timeout` | `websocket_connect_timeout(url: str, timeout: Duration) -> Result[net.WebSocket, io.Error]` |
| `net.unix_listen` | `unix_listen(path: str) -> Result[net.UnixListener, io.Error]` |
| `net.unix_connect` | `unix_connect(path: str) -> Result[net.UnixStream, io.Error]` |
| `net.unix_connect_timeout` | `unix_connect_timeout(path: str, timeout: Duration) -> Result[net.UnixStream, io.Error]` |
| `net.tls_listen` | `tls_listen(address: str, cert_pem_path: str, key_pem_path: str) -> Result[net.TlsListener, io.Error]` |
| `net.tls_connect` | `tls_connect(address: str, server_name: str, ca_pem_path: str) -> Result[net.TlsStream, io.Error]` |
| `net.tls_connect_timeout` | `tls_connect_timeout(address: str, server_name: str, ca_pem_path: str, timeout: Duration) -> Result[net.TlsStream, io.Error]` |

## Network Resource Methods

These limits apply to the methods below:

- Bounded stream read counts are `1..=67108864`.
- UDP receive counts are `1..=65535`.
- Incoming HTTP parsing accepts at most 64 headers and 16 MiB of wire data per
  message.
- WebSocket limits are 64 MiB per message and 16 MiB per frame/write buffer.

[Network Module](/manual/network) covers timeouts, EOF, UTF-8, cancellation,
and repeated headers.

| Type | API | Signature |
| --- | --- | --- |
| `net.TcpListener` | `accept` | `accept(timeout: Duration = ...) -> Result[net.TcpStream, io.Error]` |
| `net.TcpListener` | `local_addr` | `local_addr() -> Result[str, io.Error]` |
| `net.TcpListener` | `close` | `close() -> None` |
| `net.TcpStream` | `read_all` | `read_all(timeout: Duration = ...) -> Result[str, io.Error]` |
| `net.TcpStream` | `read_line` | `read_line(timeout: Duration = ...) -> Result[str \| None, io.Error]` |
| `net.TcpStream` | `read_bytes` | `read_bytes(max_bytes: int32, timeout: Duration = ...) -> Result[list[uint8] \| None, io.Error]` |
| `net.TcpStream` | `read_exact` | `read_exact(count: int32, timeout: Duration = ...) -> Result[list[uint8], io.Error]` |
| `net.TcpStream` | `write_all` | `write_all(text: str, timeout: Duration = ...) -> Result[None, io.Error]` |
| `net.TcpStream` | `write_bytes` | `write_bytes(bytes: list[uint8], timeout: Duration = ...) -> Result[None, io.Error]` |
| `net.TcpStream` | `flush` | `flush() -> Result[None, io.Error]` |
| `net.TcpStream` | `local_addr` | `local_addr() -> Result[str, io.Error]` |
| `net.TcpStream` | `peer_addr` | `peer_addr() -> Result[str, io.Error]` |
| `net.TcpStream` | `shutdown_read` | `shutdown_read() -> Result[None, io.Error]` |
| `net.TcpStream` | `shutdown_write` | `shutdown_write() -> Result[None, io.Error]` |
| `net.TcpStream` | `shutdown_both` | `shutdown_both() -> Result[None, io.Error]` |
| `net.TcpStream` | `close` | `close() -> None` |
| `net.UdpSocket` | `send_text` | `send_text(address: str, text: str, timeout: Duration = ...) -> Result[None, io.Error]` |
| `net.UdpSocket` | `send_bytes` | `send_bytes(address: str, bytes: list[uint8], timeout: Duration = ...) -> Result[None, io.Error]` |
| `net.UdpSocket` | `recv` | `recv(max_bytes: int32, timeout: Duration = ...) -> Result[list[uint8] \| None, io.Error]` |
| `net.UdpSocket` | `recv_from` | `recv_from(max_bytes: int32, timeout: Duration = ...) -> Result[net.UdpDatagram \| None, io.Error]` |
| `net.UdpSocket` | `local_addr` | `local_addr() -> Result[str, io.Error]` |
| `net.UdpSocket` | `peer_addr` | `peer_addr() -> Result[str, io.Error]` |
| `net.UdpSocket` | `close` | `close() -> None` |
| `net.UdpDatagram` | `address` | `address() -> str` |
| `net.UdpDatagram` | `bytes` | `bytes() -> list[uint8]` |
| `net.UdpDatagram` | `text` | `text() -> Result[str, io.Error]` |
| `net.HttpListener` | `accept` | `accept(timeout: Duration = ...) -> Result[net.HttpExchange, io.Error]` |
| `net.HttpListener` | `local_addr` | `local_addr() -> Result[str, io.Error]` |
| `net.HttpListener` | `close` | `close() -> None` |
| `net.HttpExchange` | `method` | `method() -> str` |
| `net.HttpExchange` | `path` | `path() -> str` |
| `net.HttpExchange` | `headers` | `headers() -> dict[str, str]` |
| `net.HttpExchange` | `body_text` | `body_text() -> Result[str, io.Error]` |
| `net.HttpExchange` | `body_bytes` | `body_bytes() -> list[uint8]` |
| `net.HttpExchange` | `respond_text` | `respond_text(status: int32, text: own str, headers: own dict[str, str]) -> Result[None, io.Error]` |
| `net.HttpExchange` | `respond_bytes` | `respond_bytes(status: int32, bytes: own list[uint8], headers: own dict[str, str]) -> Result[None, io.Error]` |
| `net.WebSocketListener` | `accept` | `accept(timeout: Duration = ...) -> Result[net.WebSocket, io.Error]` |
| `net.WebSocketListener` | `local_addr` | `local_addr() -> Result[str, io.Error]` |
| `net.WebSocket` | `send_text` | `send_text(text: str, timeout: Duration = ...) -> Result[None, io.Error]` |
| `net.WebSocket` | `send_bytes` | `send_bytes(bytes: list[uint8], timeout: Duration = ...) -> Result[None, io.Error]` |
| `net.WebSocket` | `recv_text` | `recv_text(timeout: Duration = ...) -> Result[str \| None, io.Error]` |
| `net.WebSocket` | `recv_bytes` | `recv_bytes(timeout: Duration = ...) -> Result[list[uint8] \| None, io.Error]` |
| `net.WebSocket` | `close` | `close() -> None` |
| `net.UnixListener` | `accept` | `accept(timeout: Duration = ...) -> Result[net.UnixStream, io.Error]` |
| `net.UnixListener` | `close` | `close() -> None` |
| `net.UnixStream` | `read_line` | `read_line(timeout: Duration = ...) -> Result[str \| None, io.Error]` |
| `net.UnixStream` | `read_exact` | `read_exact(count: int32, timeout: Duration = ...) -> Result[list[uint8], io.Error]` |
| `net.UnixStream` | `write_all` | `write_all(text: str, timeout: Duration = ...) -> Result[None, io.Error]` |
| `net.UnixStream` | `close` | `close() -> None` |
| `net.TlsListener` | `accept` | `accept(timeout: Duration = ...) -> Result[net.TlsStream, io.Error]` |
| `net.TlsListener` | `local_addr` | `local_addr() -> Result[str, io.Error]` |
| `net.TlsListener` | `close` | `close() -> None` |
| `net.TlsStream` | `read_line` | `read_line(timeout: Duration = ...) -> Result[str \| None, io.Error]` |
| `net.TlsStream` | `read_exact` | `read_exact(count: int32, timeout: Duration = ...) -> Result[list[uint8], io.Error]` |
| `net.TlsStream` | `write_all` | `write_all(text: str, timeout: Duration = ...) -> Result[None, io.Error]` |
| `net.TlsStream` | `close` | `close() -> None` |

## Process

[Process Module](/manual/process) covers defaults, process groups, and
supervisor behavior.

| API | Signature |
| --- | --- |
| `process.inherit` | `inherit() -> process.Stdio` |
| `process.null` | `null() -> process.Stdio` |
| `process.pipe` | `pipe() -> process.Stdio` |
| `process.supervisor` | `supervisor() -> process.Supervisor` |
| `process.start` | `start(command: list[str], cwd: str \| None = ..., env: dict[str, str] = ..., stdin: process.Stdio = ..., stdout: process.Stdio = ..., stderr: process.Stdio = ..., group: bool = ...) -> Result[process.Child, process.Error]` |
| `process.run` | `run(command: list[str], cwd: str \| None = ..., env: dict[str, str] = ..., stdin: process.Stdio = ..., stdout: process.Stdio = ..., stderr: process.Stdio = ..., timeout: Duration = ..., group: bool = ...) -> Result[process.Completed, process.Error]` |
| `process.Child.stdin` | `stdin() -> process.Pipe \| None` |
| `process.Child.stdout` | `stdout() -> process.Pipe \| None` |
| `process.Child.stderr` | `stderr() -> process.Pipe \| None` |
| `process.Child.wait` | `wait(timeout: Duration = ...) -> process.Wait` |
| `process.Child.wait_or_none` | `wait_or_none(timeout: Duration = ...) -> Result[process.ExitStatus \| None, process.Error]` |
| `process.Child.wait_ok` | `wait_ok(timeout: Duration = ...) -> Result[process.ExitStatus, process.Error]` |
| `process.Child.kill` | `kill() -> Result[None, process.Error]` |
| `process.Child.terminate` | `terminate() -> Result[None, process.Error]` |
| `process.Child.close` | `close() -> None` |
| `process.Pipe.read_all` | `read_all() -> Result[str, process.Error]` |
| `process.Pipe.read_line` | `read_line(timeout: Duration = ...) -> Result[str \| None, process.Error]` |
| `process.Pipe.read_bytes` | `read_bytes(max_bytes: int32, timeout: Duration = ...) -> Result[list[uint8] \| None, process.Error]` |
| `process.Pipe.write_all` | `write_all(text: str, timeout: Duration = ...) -> Result[None, process.Error]` |
| `process.Pipe.write_bytes` | `write_bytes(bytes: list[uint8], timeout: Duration = ...) -> Result[None, process.Error]` |
| `process.Pipe.flush` | `flush() -> Result[None, process.Error]` |
| `process.Pipe.close` | `close() -> None` |
| `process.Completed.status` | `status() -> process.ExitStatus` |
| `process.Completed.success` | `success() -> bool` |
| `process.Completed.stdout` | `stdout() -> str` |
| `process.Completed.stdout_bytes` | `stdout_bytes() -> list[uint8]` |
| `process.Completed.stderr` | `stderr() -> str` |
| `process.Completed.stderr_bytes` | `stderr_bytes() -> list[uint8]` |
| `process.Completed.check` | `check() -> Result[None, process.Error]` |
| `process.Supervisor.start` | `start(name: own str, command: own list[str], cwd: own (str \| None) = ..., env: own dict[str, str] = ..., stdin: own process.Stdio = ..., stdout: own process.Stdio = ..., stderr: own process.Stdio = ..., restart: own process.RestartPolicy = ..., backoff: own Duration = ..., max_restarts: own int32 = ..., group: own bool = ...) -> Result[None, process.Error]` |
| `process.Supervisor.wait` | `wait(timeout: Duration = ...) -> process.SupervisorWait` |
| `process.Supervisor.wait_or_none` | `wait_or_none(timeout: Duration = ...) -> Result[process.SupervisorEvent \| None, process.Error]` |
| `process.Supervisor.stop` | `stop() -> Result[None, process.Error]` |
| `process.Supervisor.is_empty` | `is_empty() -> bool` |
| `process.Supervisor.close` | `close() -> None` |

Pipe `read_bytes` returns `Ok(None)` only at end of file. Timeout and
cancellation are `process.Error` variants. Whole and captured reads are capped
at 64 MiB.

`process.Completed.stdout()` and `.stderr()` raise a runtime diagnostic on
invalid UTF-8. Use the byte accessors to read untrusted output safely.

## Sandbox

[Sandbox Module](/manual/sandbox) covers behavior, limits and what each system
enforces.

| API | Signature |
| --- | --- |
| `sandbox.run` | `run(limits: sandbox.Limits, function, arguments...) -> Result[T, sandbox.Error]` |
| `sandbox.Limits` | `Limits(memory: str \| None = None, cpu: Duration \| None = None, wall: Duration \| None = None, read: list[str] = [], write: list[str] = [], net: list[str] = [], env: list[str] = [], allow_partial: bool = false)` |
| `sandbox.Error` | `Trapped(trap: control.Trap)`, `OutOfMemory(limit: str)`, `OutOfCpu(limit: Duration)`, `TimedOut(limit: Duration)`, `Exited(status: int64)`, `Crashed(signal: int64)`, `Unsupported(limit: str, reason: str)`, `Invalid(message: str)`, `Failed(message: str)` |

## Builtin Enum Variants

Each builtin enum and its variants, with payload fields.

| Type | Variants |
| --- | --- |
| `Lookup[T]` | `Found(value: own T)`, `Missing` |
| `Poll[T]` | `Ready(value: own T)`, `Unavailable` |
| `Result[T, E]` | `Ok(value: own T)`, `Err(error: own E)` |
| `SendError[T]` | `Closed(value: own T)`, `Cancelled(value: own T)`, `TimedOut(value: own T)`, `Full(value: own T)` |
| `QueueReceive[T]` | `Item(value: own T)`, `Closed`, `TimedOut`, `Cancelled` |
| `TaskResult[T]` | `Ready(value: own T)`, `Error(message: own str)`, `TimedOut`, `Cancelled` |
| `SelectOutcome[Q, T]` | `Queue(index: own int64, outcome: own QueueReceive[Q])`, `Task(index: own int64, outcome: own TaskResult[T])`, `Deadline(index: own int64)`, `Cancelled` |
| `WaitAny[T]` | `Ready(index: own int64, value: own T)`, `Error(index: own int64, message: own str)`, `TimedOut`, `Cancelled` |
| `WaitAll[T]` | `Ready(values: own list[T])`, `Error(index: own int64, message: own str)`, `TimedOut`, `Cancelled` |
| `bytes.Error` | `InvalidUtf8(index: own int32)`, `InvalidHexLength(length: own int32)`, `InvalidHexDigit(index: own int32, byte: own uint8)`, `InvalidBase64(index: own int32)` |
| `io.Error` | `NotFound`, `PermissionDenied`, `AlreadyExists`, `IsDirectory`, `ConnectionRefused`, `ConnectionReset`, `ConnectionAborted`, `NotConnected`, `AddrInUse`, `AddrNotAvailable`, `BrokenPipe`, `TimedOut`, `WouldBlock`, `UnexpectedEof`, `InvalidInput`, `InvalidData`, `Closed`, `Cancelled`, `Other(message: own str)` |
| `process.Stdio` | `Inherit`, `Null`, `Pipe` |
| `process.ExitStatus` | `Exited(code: own int32)`, `Signaled(signal: own int32)` |
| `process.Wait` | `Exited(status: own process.ExitStatus)`, `TimedOut`, `Cancelled`, `Failed(error: own process.Error)` |
| `process.RestartPolicy` | `Never`, `OnFailure`, `Always` |
| `process.Error` | `NoCommand`, `TimedOut`, `Cancelled`, `Io(error: own io.Error)`, `Spawn(message: own str)`, `Other(message: own str)` |
| `process.SupervisorEvent` | `Exited(name: own str, status: own process.ExitStatus, restart_count: own int32)`, `Restarted(name: own str, status: own process.ExitStatus, restart_count: own int32)`, `Failed(name: own str, error: own process.Error, restart_count: own int32)` |
| `process.SupervisorWait` | `Event(event: own process.SupervisorEvent)`, `TimedOut`, `Cancelled` |
| `sqlite.Value` | `Null`, `Int(int64)`, `Float(float64)`, `Text(str)`, `Blob(list[uint8])` |
| `sqlite.Error` | `Sqlite(code: int64, extended_code: int64, message: str)`, `Constraint(code: int64, extended_code: int64, message: str)`, `Busy(code: int64, extended_code: int64, message: str)`, `TypeMismatch(column: str, expected: str, found: str)`, `InvalidArgument(message: str)`, `Closed` |

## SQLite

`sqlite.open`, `sqlite.open_read_only`, `sqlite.open_memory`, `sqlite.version`, `sqlite.error_code`, `sqlite.extended_error_code`, and `sqlite.error_message` provide bundled SQLite access through `sqlite.Connection`, `sqlite.Statement`, `sqlite.Transaction`, and `sqlite.Row`. [SQLite Module](/manual/sqlite)

Design records: [ADR-0019](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0019-duration-conversion-and-timer-policy.md)
for Duration conversion,
[ADR-0032](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0032-guarded-lightweight-task-stacks.md)
for task stack sizes, and
[ADR-0033](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0033-structural-transfer-and-task-results.md)
for Transfer, task results, and Queue payloads.

## Archives (`zip` And `tar`)

[Archive Modules](/manual/archives) documents streaming archive readers,
writers, extraction options, security rules, and error variants.

| API | Signature | Behavior |
| --- | --- | --- |
| `zip.open` | `open(path: str) -> Result[zip.Reader, zip.Error]` | Opens a file-backed zip archive without loading entry payloads into memory. |
| `zip.open_bytes` | `open_bytes(data: list[uint8]) -> Result[zip.Reader, zip.Error]` | Opens a zip archive from bytes. |
| `zip.create` | `create(path: str) -> Result[zip.Writer, zip.Error]` | Creates a streaming zip writer at `path`. |
| `zip.Reader.entries` / `list` | `entries(self) -> Result[list[zip.EntryInfo], zip.Error]` | Returns central-directory entry metadata. |
| `zip.Reader.read_entry` | `read_entry(self, name: str, max_bytes: int64 = 67108864) -> Result[list[uint8], zip.Error]` | Reads entry bytes up to `max_bytes`. |
| `zip.Reader.read_entry_string` | `read_entry_string(self, name: str, max_bytes: int64 = 67108864) -> Result[str, zip.Error]` | Reads entry as strict UTF-8 up to `max_bytes`. |
| `zip.Reader.open_entry` | `open_entry(self, name: str) -> Result[zip.EntryReader, zip.Error]` | Opens a streaming chunk reader for entry `name`. |
| `zip.Reader.extract_all` | `extract_all(self, target_dir: str, options: zip.ExtractOptions \| None = None) -> Result[zip.ExtractReport, zip.Error]` | Extracts all entries under path, link, entry-count, and byte limits. |
| `zip.EntryReader.read_chunk` | `read_chunk(mut self, max_bytes: int64 = 65536) -> Result[list[uint8] \| None, zip.Error]` | Reads up to `max_bytes` decompressed bytes, or `None` at EOF. |
| `zip.EntryReader.read_all` | `read_all(mut self, max_bytes: int64 = 67108864) -> Result[list[uint8], zip.Error]` | Reads remaining entry bytes up to `max_bytes`. |
| `zip.Writer.add_bytes` | `add_bytes(mut self, name: str, data: list[uint8], method: zip.Method \| None = None) -> Result[None, zip.Error]` | Adds a byte slice entry, defaulting to `zip.Method.Deflate`. |
| `zip.Writer.add_file` | `add_file(mut self, archive_name: str, source_path: str, method: zip.Method \| None = None) -> Result[None, zip.Error]` | Streams a file on disk into the archive, defaulting to `zip.Method.Deflate`. |
| `zip.Writer.add_dir` | `add_dir(mut self, name: str) -> Result[None, zip.Error]` | Adds a directory entry. |
| `zip.Writer.finish` | `finish(mut self) -> Result[None, zip.Error]` | Writes the central directory, flushes, and closes the writer. |
| `tar.open` | `open(path: str) -> Result[tar.Reader, tar.Error]` | Opens an uncompressed tar file for streaming reads. |
| `tar.open_gz` | `open_gz(path: str) -> Result[tar.Reader, tar.Error]` | Opens a gzip-compressed tar file for streaming reads. |
| `tar.open_bytes` | `open_bytes(data: list[uint8]) -> Result[tar.Reader, tar.Error]` | Opens an uncompressed tar archive from bytes. |
| `tar.open_gz_bytes` | `open_gz_bytes(data: list[uint8]) -> Result[tar.Reader, tar.Error]` | Opens a gzip-compressed tar archive from bytes. |
| `tar.create` | `create(path: str) -> Result[tar.Writer, tar.Error]` | Creates a streaming uncompressed tar writer at `path`. |
| `tar.open_zst` | `open_zst(path: str, max_bytes: int64 = 268435456) -> Result[tar.Reader, tar.Error]` | Streams a Zstandard tar file. |
| `tar.open_zst_bytes` | `open_zst_bytes(data: list[uint8], max_bytes: int64 = 268435456) -> Result[tar.Reader, tar.Error]` | Streams a Zstandard tar archive from bytes. |
| `tar.create_zst` | `create_zst(path: str, level: int64 = 3) -> Result[tar.Writer, tar.Error]` | Creates a Zstandard tar writer. |
| `tar.create_gz` | `create_gz(path: str, level: int64 = 6) -> Result[tar.Writer, tar.Error]` | Creates a streaming gzip-compressed tar writer at `path`. |
| `tar.Reader.next_entry` | `next_entry(mut self) -> Result[tar.Entry \| None, tar.Error]` | Advances to the next streaming entry or `None` at EOF. |
| `tar.Reader.entries` / `list` | `entries(mut self) -> Result[list[tar.EntryInfo], tar.Error]` | Lists metadata for all remaining entries. |
| `tar.Reader.extract_all` | `extract_all(mut self, target_dir: str, options: tar.ExtractOptions \| None = None) -> Result[tar.ExtractReport, tar.Error]` | Extracts remaining entries under path, link, entry-count, and byte limits. |
| `tar.Entry.read_chunk` | `read_chunk(mut self, max_bytes: int64 = 65536) -> Result[list[uint8] \| None, tar.Error]` | Reads up to `max_bytes` bytes of the current entry, or `None` at EOF. |
| `tar.Entry.read_all` | `read_all(mut self, max_bytes: int64 = 67108864) -> Result[list[uint8], tar.Error]` | Reads remaining entry bytes up to `max_bytes`. |
| `tar.Entry.read_string` | `read_string(mut self, max_bytes: int64 = 67108864) -> Result[str, tar.Error]` | Reads remaining entry bytes as strict UTF-8 up to `max_bytes`. |
| `tar.Writer.add_bytes` | `add_bytes(mut self, name: str, data: list[uint8]) -> Result[None, tar.Error]` | Writes a byte entry. |
| `tar.Writer.add_file` | `add_file(mut self, archive_name: str, source_path: str) -> Result[None, tar.Error]` | Streams a file on disk into the archive. |
| `tar.Writer.add_dir` | `add_dir(mut self, name: str) -> Result[None, tar.Error]` | Adds a directory entry. |
| `tar.Writer.finish` | `finish(mut self) -> Result[None, tar.Error]` | Writes the tar trailer, finishes gzip when enabled, and closes the writer. |

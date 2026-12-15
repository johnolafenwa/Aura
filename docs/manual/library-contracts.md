# Library Contracts

A standard library function can carry a contract like any other function.
`aura verify` proves the `requires` at each call and assumes the `ensures`
of the result, so a program learns what a library call returns. This page
lists the library contracts and shows how to add one.

## What Callers Get

A call into the library uses the callee's contract:

```aura
import random

def roll() -> int64:
    ensures 1 <= result and result <= 6
    return random.secure_int(1, 7)


def main():
    print(roll())
```

`random.secure_int` promises `lo <= result and result < hi`, so the
`ensures` of `roll` is proved.

A `requires` of a library function that a call cannot be shown to meet
leaves the caller [runtime-checked](/manual/verification#function-statuses),
not failed. The library checks it when the call runs, as a list checks its
index. A call the solver shows breaks it, such as `random.secure_int(5, 5)`,
is reported with a counterexample like any other check. The bounds and
shape checks of `Array` and `tensor` members count the same way.

## The Contracts Today

| Module | Function | Contract |
| --- | --- | --- |
| `random` | `secure_int(lo, hi)` | `requires lo < hi`; `ensures lo <= result and result < hi` |
| `random` | `secure_bytes(n)` | `requires n >= 0`; `ensures result.len() == n` |
| `numbers` | `BigInt.sign`, `Decimal.sign` | `ensures -1 <= result and result <= 1` |
| `numbers` | `BigInt.compare`, `Decimal.compare` | `ensures -1 <= result and result <= 1` |
| `numbers` | `BigInt.bit_length` | `ensures result >= 0` |
| `numbers` | `BigInt.pow`, `Decimal.pow` | `requires exponent >= 0` |
| `numbers` | `factorial(value)` | `requires value >= 0` |
| `collections` | `len` of `Deque`, `Heap`, `SortedMap`, `SortedSet` | `ensures result >= 0` |
| `simd` | `min` and `max` of `I64x2`, `I64x4` | each lane is at most, or at least, both inputs' lanes |
| `simd` | `abs` of `I64x2`, `I64x4` | every lane is at least 0 |
| `simd` | `to_list` of every lane type | `len(result)` is the lane count |
| prelude | `Ord` methods of the numbers and `str` | `ensures result == (self < rhs)`, and the same for `<=`, `>`, `>=` |
| prelude | `From` between integer types | `ensures result == value as T` |
| `csv` | `max_record_bytes()` | `ensures result == 67108864` |
| `http` | `idle_connections()` | `ensures 0 <= result and result <= 64` |
| `http` | `Response.ok()` | `ensures result == (self.status >= 200 and self.status < 300)` |
| `regex` | Host searches behind `count`, `split` and `matches` | A nonnegative count, at least one split piece and an even number of packed offsets. The public methods have no clauses. |
| `toml` | `is_valid(text)` | `ensures text != "" or result` |
| `random` | `Rng.next_int(lo, hi)` | `requires lo < hi`; `ensures lo <= result and result < hi` |
| `random` | `Rng.next_float()` | `ensures 0.0 <= result and result < 1.0` |
| `random` | `Rng.shuffle(values)` | keeps `len(values)`; the new order is not modeled |
| `time` | `DateTime` | invariants: Unix seconds of the years 1 to 9999, `nanosecond()` from 0 to 999,999,999, `offset_minutes()` from -1439 to 1439 |
| `time` | `DateTime.month`, `day`, `hour`, `minute`, `second` | `1..12`, `1..31`, `0..23`, `0..59`, `0..59`, each bound included |
| `time` | `DateTime.weekday`, `day_of_year` | `1..7`, `1..366` |
| `time` | `DateTime.year` | `0..10000`: the date at an offset can fall one day outside the years 1 to 9999 |
| `time` | `DateTime.unix`, `unix_ms` | inside the years 1 to 9999 |
| `sync` | `Map.len` | `ensures result >= 0` |

`io` has no contract: its functions return a `Result` with no number the
verifier could bound. Other library calls, including those of `json`, `yaml`
and `xml`, have no contract yet. The verifier knows nothing about their results.

### Array and Tensor Members

The verifier follows the shape of each `Array` and `tensor` member below.
Its run-time check is a library precondition, so an unproved one leaves the
caller runtime-checked.

| Member | Check | Result shape |
| --- | --- | --- |
| `permute(axes)` | one axis for each dimension, each named once; a tensor's empty list reverses the axes | the dimensions in the order of `axes` |
| tensor `slice(dim, start, stop, step)` | `dim` inside the rank, `step >= 1` | axis `dim` holds the elements the clamped bounds select |
| tensor `expand(shape)` | the tensor's shape broadcasts to `shape` | `shape` |
| tensor `softmax(dim)`, `log_softmax(dim)` | `dim` inside the rank | unchanged |
| tensor `min`, `max`, `mean` | the axis, or the whole tensor without `dim`, has an element | the reduced shape |
| Array `sum`, `min`, `max`, `mean` along an axis | the axis is inside the rank; it has an element, except for `sum` | the shape without that axis |

`permute` and `expand` are followed when their list is a literal of at most
eight values. The elements of these results, the tensor casts, `argmax`,
`argmin`, `cat` and `where` are not modeled.

## Two Kinds of Library Function

- **Aura source.** A module with an Aura part keeps it in
  `crates/aura-compiler/std/<module>.au`. Its functions carry contracts in
  the usual way, and `aura verify --std <module>` proves them against
  their bodies.
- **Host functions.** A function the runtime provides has a signature but
  no Aura body. Its contract goes in
  `crates/aura-compiler/std/contracts/<module>.au`. The verifier trusts it,
  and every call checks each clause where it enters and leaves the
  runtime.

## Adding a Contract to Aura Source

1. Write the `requires` and `ensures` lines at the top of the function, as
   [Contracts](/manual/contracts) describes.
2. Rebuild the compiler: the library source is part of the binary.
3. Run `aura verify --std <module> --report`. It exits 1 when a function of
   the module is failed, and prints that function's open checks.
4. If the body cannot be proved, because it reads a counter the verifier
   cannot relate to the data, mark the function
   `@trusted("why the contract holds")`. Its clauses are then checked on
   entry and return.
5. Add a test that a caller relies on the contract. The tests of the
   verifier live in `crates/aura-compiler/src/verify_library_tests.rs`.

```aura fragment
    public def len(self) -> int64:
        """The number of values in the queue."""
        ensures result >= 0
        if self.store.len() > 0:
            return collections.__aura_len(self.store[0])
        return self.left.len() + self.right.len()
```

## Adding a Contract to a Host Function

A contract file holds one declaration for each host function it covers.
A declaration repeats the function's signature exactly, carries
`@trusted("reason")`, and has only `requires` and `ensures` lines. The
file imports its own module.

```aura fragment
# crates/aura-compiler/std/contracts/random.au
import random


@trusted("the runtime draws from the operating system's secure source")
def secure_int(lo: int64, hi: int64) -> int64:
    requires lo < hi
    ensures lo <= result and result < hi
```

1. Find the signature in `crates/aura-compiler/src/builtin_modules.rs`, or
   with `aura doc`. Parameter names and types must match it.
2. Write the declaration in `std/contracts/<module>.au`. For a new file, add
   it to `SOURCES` in `crates/aura-compiler/src/host_contracts.rs`.
3. State only what the runtime guarantees for every input. A wrong
   `ensures` makes proofs of callers wrong until the run-time check
   catches it.
4. Keep clauses to what [the verifier models](/manual/verification#what-it-models):
   integer arithmetic, comparisons, `len(x)` or `x.len()`, and fields.
   A call of another function in a clause is modeled only for a `spec def`.
5. Run `cargo test -p aura-compiler --lib host_contracts`, which checks
   every contract file, and add a caller test as above.

A host function with a contract is called through a small Aura body that
checks the clauses, so it costs one extra call. Avoid contracts on host
functions inside hot loops unless they are cheap to check.

A broken host contract stops the program with `AU4009` and names the
clause in the contract file, as in
`` `requires` clause failed: `lo < hi` `` at
`<std>/contracts/random.au:11:14`.

## Limits

- A clause can call only a `spec def`. A contract cannot say
  `index < self.len()` through an ordinary method, so the bounds of
  `Deque.at` and similar members stay run-time checks.
- `aura verify --std` covers modules with an Aura part. A host-only module
  has no body to prove.

Design record: [ADR-0238](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0238-library-contracts.md),
[ADR-0239](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0239-library-requires-status.md).

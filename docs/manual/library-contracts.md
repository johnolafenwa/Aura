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

## The Library Gate

Every function of a library module with Aura source is proved or
`@trusted("reason")`. `aura verify --std all --strict` checks this, and CI
runs it on every change:

```bash
aura verify --std all --strict
```

It fails with `AU5240` when a library function is runtime-checked, and on
any [spec lint](/manual/verification#spec-lints). A public function with no
contract carries `@allow("missing-contract")` under a comment that says
why:

```aura fragment
    # no-contract: the gradient lives in host memory beside the held tensor, whose shape no clause can name
    @property
    @allow("missing-contract")
    public def grad(self) -> Tensor[T]:
```

Because the gate proves them, a program does not check the `ensures` of a
library function that is not trusted. A library `requires` stays checked
on every call. A trusted library function and a host contract keep every
clause as a run-time check.

## The Contracts Today

Run `aura verify --std <module> --report` to list each function of a module
and its status. The source under `crates/aura-compiler/std/` holds the exact
clauses. What callers learn, by module:

| Module | Contracts |
| --- | --- |
| prelude | `Ord` methods of the numbers and `str` give `result == (self < rhs)`, and the same for `<=`, `>`, `>=`. `From` between integer types gives `result == value as T`. |
| `random` | `secure_int(lo, hi)` and `Rng.next_int(lo, hi)` require `lo < hi` and give `lo <= result < hi`. `secure_bytes(n)` gives `n` bytes. `Rng.next_float()` is in `[0, 1)`. `Rng.shuffle` keeps the length. |
| `collections` | A push, `set` or `add` leaves the collection non-empty and `clear` empties it. A found lookup or a true `contains` means the collection is not empty. `len` is at least 0. |
| `numbers` | `sign` and `compare` are -1, 0 or 1. `BigInt.from_int`, `copy`, `abs` and `to_int` relate to the integer they hold. `parse` of empty text and `from_float` of a value that is not finite give `None`. `to_float` is never NaN. Radix, shift, digit and exponent arguments carry the `requires` the runtime enforces. |
| `simd` | `splat` sets every lane. `load` and `store` require the lanes to fit the list and, for integer lanes, give each lane's value. Integer `abs` requires no lane at the least `int64`. Float `min`, `max`, `abs` and `sqrt` state their lanes, NaN included. `to_list` has one element per lane. |
| `tensor` | Shape facts for layers and functions: `linear` keeps the rank and gives `weight`'s columns as the last axis, `conv2d` and the pools give 4 axes with the batch first, `cross_entropy` gives `[1]`, `dropout` keeps the shape. `cat` requires at least one tensor, and `rand`, `randn`, `arange` and `one_hot` require sizes of at least 0. |
| `time` | `DateTime` invariants keep Unix seconds inside the years 1 to 9999, `nanosecond()` from 0 to 999,999,999 and `offset_minutes()` from -1439 to 1439. The calendar fields have their ranges. `add` and `sub` keep the offset. |
| `tz` | Offsets are from -93599 to 93599 seconds. `available()` is sorted with no duplicates. `lookup` of `UTC` gives offset 0. |
| `fs` | `Mmap.get` requires a non-negative index. `walk` gives lists of equal length. Permissions keep the flag or mode they were made with. |
| `http` | `Response.ok()` is `200 <= status < 300`. A response's header fields come in pairs. `idle_connections()` is from 0 to 64. |
| `image` | `Image.new` and `Image.filled` give the requested size. `get` and `set` require coordinates and a channel inside the image, and `set` stores the value. Encoders require a PNG level from 0 to 9 or a JPEG quality from 1 to 100. |
| `sqlite` | Change counts are at least 0. `Row.get` succeeds exactly for an index inside the row, and `as_tupleN` exactly for a row of `N` cells. An open connection, statement or transaction has a live handle. |
| `zip`, `tar`, `zstd` | A closed reader or writer has handle 0, and calls on it give `Err`. Chunk sizes, levels and byte limits carry the `requires` the runtime enforces. Entry lists have consistent lengths. |
| `crypto` | Digests, keys, nonces, tags and signatures have their sizes. Sealing adds 16 bytes and opening removes them. `secure_bytes(n)` gives `n` bytes. Key derivation requires a 16-byte salt. |
| `regex` | `count` is at least 0 and `split` gives at least one piece. A match lies inside the text. `Captures` hold two offsets per group. |
| `json` | The helpers behind derived codecs are proved. `parse` and `dumps` have no contract. |
| `csv` | Reading or writing with an invalid dialect gives `Err`. `max_record_bytes()` is 67,108,864. |
| `toml` | `is_valid("")` is true. |
| `bytes`, `gzip`, `path` | Hex and base64 encodings have their lengths, SHA-256 and HMAC give 32 bytes, gzip levels are 0 to 9, and `path.join` is at least as long as its last part. |
| `control` | `Trap.describe` starts with the code and message. |

`io`, `net` and `process` have no contract: their results are bytes, text
and handles with no number the verifier could bound.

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
eight values. The elements of these results and the shapes of `argmax`,
`argmin`, `cat` and `where` are not modeled.

### Tensor Dtype and Device

The verifier reads the dtype from `Tensor[E]` and follows the device with
the shape. Elementwise operations and `matmul` require both tensors to
share a device. Comparisons produce `Tensor[bool]`. Casts keep shape and
device and change the dtype. A transfer with `to(device)` changes only
the device. A `float64` tensor requires a CPU or CUDA device.

An integer tensor takes an integer scalar that fits its dtype. A mask
does not accept a numeric scalar or a cast to a numeric dtype. Casts
that depend on the individual elements, such as conversion from
`float32` to `int32`, keep their runtime checks.

See [Metadata Contracts](/manual/tensors#metadata-contracts) for a
function that checks the inputs and gives callers the result's device.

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
3. Run `aura verify --std <module> --strict --report`. It exits 1 when a
   function of the module is failed or runtime-checked, or a spec lint
   fires, and prints the open checks.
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
        return self.left.len().saturating_add(self.right.len())
```

A function whose `ensures` the gate proves costs nothing at run time. A
trusted one checks its clauses on every call, so keep the clauses of a hot
trusted function cheap: integer comparisons, not a `forall` or a copy of a
list in `old()`.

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

- A clause can call only a `spec def`. A collection whose length comes from
  an ordinary method cannot state `index < self.len()`, so the bounds of
  `Deque.at` and similar members stay run-time checks.
- A host contract file cannot name a type of a module's Aura part, such as
  `xml.Element`, or use `forall`. Such facts sit on a trusted Aura wrapper.
- `aura verify --std` covers modules with an Aura part. A host-only module
  has no body to prove.

Design record: [ADR-0238](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0238-library-contracts.md),
[ADR-0239](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0239-library-requires-status.md),
[ADR-0291](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0291-standard-library-gate.md).

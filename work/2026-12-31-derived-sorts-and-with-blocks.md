# Sorts by a derived order, and `with` blocks on objects

Three of the last feature tests of the Rust comparison suite without an owner.
ADR-0440 and ADR-0441 have the designs, and ADR-0442 the one that waits.

Times for the whole program at the `medium` size, in milliseconds, on one 4-CPU
Intel cloud machine, best of three. All answers equal those of the Rust program.

| Program | Rust | Before | After | After, against Rust |
|---|---|---|---|---|
| trait_derived_order | 41 | 430 | 75 | 1.8x |
| with_block_cleanup | 41 | 656 | 216 | 5.3x |
| object_default_fields | not changed | | | about 79x in the suite |

One `with` block took about 4,900 instructions and takes about 1,650.

## Left

- `with_block_cleanup`: the object is made in a box and freed in each round, its
  registration allocates one word, and each `sync` operation is a call.
- A derived order over an enum, tuple, list, 128-bit integer or `Duration` field,
  and that of a generic class, still calls `lt` for each comparison.
- `object_default_fields`: about 620 instructions to make, read and free each
  object. See ADR-0442.

## For the changelog

- Built programs sort objects by an order the compiler derives, `impl Ord for
  Release`, by reading each field once. A list of 172,000 objects with two numbers
  and a text sorts in under a fifth of the time.
- A `with` block on an object no longer copies it, and takes a third of the
  instructions it did for a small one.
- A method that only reads its receiver, called on a field such as
  `slot.used.add(1)`, no longer copies the field first.

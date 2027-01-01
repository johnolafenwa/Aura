# Float Maths, 128-Bit Integers and Constants in Loops

Six causes of slow programs and slow builds from the Rust comparison suite.

| Cause | Change | Record |
| --- | --- | --- |
| `math` and `Complex` calls made boxes | Entries on plain words | [ADR-0409](decisions/0409-float-maths-in-words.md) |
| 128-bit arithmetic made boxes | Two words, boxes at runtime borders | [ADR-0410](decisions/0410-hosted-wide-integers.md) |
| Index checks were asked with every float | Float definitions on demand | [ADR-0411](decisions/0411-checks-without-unread-floats.md) |
| A loop that wrote `a[i][j]` forgot the lengths of the rows | Each write says which lengths it keeps | [ADR-0416](decisions/0416-lengths-kept-by-element-writes.md) |
| A loop found the same rows of a nested list in every pass, and a read through a row view copied the row | The rows are found once before the loop, which runs on them as flat lists | [ADR-0419](decisions/0419-rows-found-once-before-a-loop.md) |
| A loop asked the runtime for a constant in each pass | One read where the function begins | below |

## Where the Code Is

- `crates/aura-runtime/src/native_float_math.rs` and `native_wide_integers.rs`
  hold the runtime entries. `runtime_abi.rs` lists them.
- `native_codegen_math.rs` compiles a `math` call, and
  `native_freestanding_i128.rs` the 128-bit operations of both kinds of build.
- `native_codegen_constant_reads.rs` moves the read of a constant.
- `verify_kept_lengths.rs` finds the lengths a loop keeps.
- `native_codegen_row_loops.rs` finds rows before a loop and copies the loop.
- `native_codegen_inline_lends.rs` finds functions that keep the box of a list, and
  `native_codegen_nested_reads.rs` lends them a row where it lies.
- `verify_exec.rs` makes float definitions lazy, and `verify.rs` builds each
  query.

## Constants in Loops

A constant that the compiler worked out is a box made on the first read and kept
until the program ends. The pass runs on native code's copy of the MIR. It reads
the constant at the start of the function and gives the loop that local, so the
loop also keeps the list's address and length in registers.

It leaves a constant whose initializer runs at start-up alone. Reading that one
early could change the order of effects or report a cycle that no run
reaches.

## Not Done

- Wrapping and saturating methods of the 128-bit types use boxes.
- `list[uint128]` keeps one box for each element.

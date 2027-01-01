# `float32` Matrix Products

How `Array[float32].matmul` runs. [ADR-0370](decisions/0370-fused-float32-matmul.md)
says what it computes and
[ADR-0371](decisions/0371-float32-matmul-kernels-and-threads.md) why it runs
this way.

## Where the Code Is

| File in `crates/aura-runtime/src` | Contents |
| --- | --- |
| `array_matmul.rs` | the kernels, their choice, and how a product is split |
| `array_pool.rs` | the helper threads |
| `array_simd.rs` | the CPU level and the thread limit, `float64` and integer products |

## Which Loop Runs

| Shape | Loop | Split over threads |
| --- | --- | --- |
| `[n, k]` by `[k]` | `by_vector` | rows |
| fewer than 24 rows | `strips` | rows by fours, then columns |
| all others | `packed_block` | the longer of rows and columns |

## Adding an Instruction Set

1. Implement `Lanes`: load, store, the fused step, and `turn`, which
   transposes a square of registers.
2. Add a `kernels!` line with the tile's rows. The tile's sums, two
   registers of the right operand and one scale must fit in the registers.
3. List the table in `available`, fastest first.

The tests run every table in `available` against a plain loop over
`f32::mul_add` and compare bits. They need a CPU that has the instruction
set, or an emulator.

## Limits

- 8-bit and 4-bit weights will need their own kernels.
- `Tensor` on the CPU device uses these kernels through `Array`.

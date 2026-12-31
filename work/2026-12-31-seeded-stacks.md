# Private Stacks With Initial Values

## Goal

Test whether a local `list[int64]` used as a stack benefits from
keeping its buffer, length and capacity in registers when it starts
with one or more values. Finish the optimization branch from the
[0.19 cutoff](2026-12-30-native-performance.md).

## Experiment

The compiler test first failed on `mut stack = [n]`. The compiler
accepts a single literal assignment. It reads the actual storage
after evaluating the literal. A second execution of that statement
starts with the new buffer. An empty list still starts with an
empty cache. Without exclusive capacity and the expected scalar
layout, the compiler uses the runtime for the next operation.

Only a private stack with appends and last-element pops qualifies.
A populated stack must also use `is_empty()`.
The program can also read elements, length and emptiness. Another
assignment, an alias, passing the list to a function or another
mutation rules out the optimization. Tasks, debugging and
freestanding builds keep the existing code.

## Checks

- All 32 focused compiler tests passed. The new fixture proved
  all 14 checks under `aura verify --strict`. It pops before the
  first push and initializes the same local with different values
  on successive loop iterations. The object test checks both the
  private stack and a stack observed by a call to `print`.
- Three initial lists at 12 sizes matched the MIR interpreter in
  both native modes. Each size used the stack four times. Larger
  inputs forced growth. The tests read positive and negative
  indices and checked that each allocated box was freed.
- An empty pop and invalid positive and negative indices preserved
  AU4003, the current length and the original native frames.
- The standalone tree traversal proved five of nine checks.
  The verifier does not bound the sum and the three arithmetic
  operations on popped node numbers. They stay runtime-checked.
- The spreadsheet matched checked and release Rust at 13 sizes.
  Record sorting matched at 15 sizes. The traversal matched the
  sum of the first N integers at 22 sizes from one to 20 million.

## Measurements

The first trial applied the change to all eligible stacks with
initial values. The table gives the median ratio of elapsed
times in paired runs on CPU 4. Each pair ran both versions, with
order alternating between pairs. The intervals resample the pairs.
A ratio below one favors the trial.

| Program | Pairs | Wall time ratio | 95% interval | CPU time ratio |
| --- | ---: | ---: | ---: | ---: |
| Tree traversal | 67 | 0.050 | 0.048 to 0.053 | 0.051 |
| Spreadsheet | 67 | 1.036 | 1.006 to 1.063 | 1.036 |
| Record sorting | 67 | 1.005 | 0.975 to 1.020 | 1.000 |
| Bytecode VM | 33 | 1.083 | 1.001 to 1.111 | 1.055 |
| Graph traversal | 33 | 1.006 | 0.949 to 1.047 | 1.006 |

The traversal starts with `[1]` and pops until the stack is empty.
For node `i`, it adds `i` to the sum and pushes `2 * i` and
`2 * i + 1` if each child is at most 14 million.

The median time fell from 469.58 ms to 24.29 ms.
The new binary won all 67 pairs. A
second core gave a paired ratio of 0.050 in 19 pairs. Both builds
returned 98,000,007,000,000. A separate count found 14,000,001
runtime emptiness checks and 14 million runtime pops before the
change and zero of either after it. The stack still grew through
three runtime pushes.

The two control programs were byte-for-byte identical across
versions. The VM's first 33 pairs still suggested a slowdown.
Repeats on CPUs 2 and 4 brought the pooled ratio to 1.000 over
241 pairs. Record sorting measured 1.003 over 176 pairs. The
spreadsheet took 1.022 over 275 pairs. Resampling within each
spreadsheet run gave an interval from 1.009 to 1.047.

The traversal calls `is_empty()`. The spreadsheet and the sort
compare the length with zero. That comparison can already read a scalar list's
length directly. The broad change added live state without saving
runtime calls in either program. Keep the existing code for
populated stacks that use only the length comparison.

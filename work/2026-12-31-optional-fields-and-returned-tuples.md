# Optional fields and returned tuples

## Goal

After the [first round](2026-12-31-enums-and-heaps.md), `score_tree` was still
31 times slower than ordinary Rust at 400,000 players, and the example
`tensor_metadata` took longer to build than on 0.19.0. Find the general causes
and fix those. The benchmark program did not change.

## Result

Milliseconds, medians of five runs of a release build on a four-core x86-64
Linux host with nothing else running. "First round" is from the first note, on
the same host while others used it.

| Program | First round | Now | Ordinary Rust | Expert Rust | Now / ordinary |
| --- | ---: | ---: | ---: | ---: | ---: |
| score_tree, 2,000 players | 41 | 5.0 | 3.1 | 2.6 | 1.6 |
| score_tree, 400,000 players | 27,500 | 2,121 | 804 | 81 | 2.6 |
| petgraph_dijkstra, 25,000 nodes | 460 | 437 | 106 | 57 | 4.1 |
| rhai_script, 5 rounds | 277 | 278 | 91 | 68 | 3.1 |

`score_tree` is still slower than ordinary Rust, and 26 times slower than the
expert version at 400,000 players. 0.19.0 did not finish that size in 30
minutes. The other two programs did not change.

`tensor_metadata` builds in 3.3 to 3.6 s, against about 7.0 s before and 6.0 s
on 0.19.0. The program comes out byte for byte the same.

## Causes and changes

The design is in
[ADR-0403](../architecture_docs/decisions/0403-optional-fields-and-returned-tuples-need-no-boxes.md).

- A `Node | None` field held a box for the union around the box of the node.
  The field is now the node's own box, or null.
- Taking such a field out, or putting one back, looked the field up by its name.
  Generated code now does both where the field lies.
- A returned pair made a box for the tuple and one for each union in it, which
  the caller emptied and freed. The pair now travels as words.
- An optimized build ran the first LLVM passes on every function of an imported
  module and then dropped those the program never reaches. It now leaves them
  out first. A private routine with machine attributes counts as reached.

## What is left

- An object is a box that points to its fields, so each step down a tree reads
  memory twice, where Rust reads it once. Most of the remaining time in
  `score_tree` is there.
- Moving a box between a field and a local costs a call to the runtime.
- An edit through an optional field by its name, such as `self.left.x = 1`,
  still takes the member out and puts it back.
- `return (parts[0].clone(), parts)` passes `aura check` and is refused by
  `aura run` and `aura build`. 0.19.0 does the same. This work does not
  change it.

## Checks

- 2,118 runtime tests passed.
- 3,549 of 3,550 compiler library tests passed. The other one needs a user
  other than root.
- All run-pass fixtures were built and run natively. Three differ from their
  expected output, as they did before: `io_write_builtin`,
  `scheduler_mixed_wakeups` and `task_fresh_copy_opaque_result_unobserved`.
- 210 programs, 140 of them random programs aimed at this change, ran with
  freed memory overwritten. 205 agreed with the interpreter, none differed, and
  5 were refused at build, as before.
- `score_tree` printed the same as the Rust version at 2,000, 20,000 and
  400,000 players.
- Clippy passed for all targets of the four main crates.

# Results of the fresh trial

Measured on 31 December 2026 on one 4-CPU Intel Linux container. Medians of 7
runs in turns, or one run where Aura took over 10 s. `0.19.0` is the released
build and `fixes` is commit `9ac04050c`. All answers were correct on both.
The programs were frozen in commit `2f03cc9c` before the first Aura timing.
Raw times are in [results.json](results.json).

| Program | Half | Rust ms | 0.19.0 ms | Fixes ms | 0.19.0 / Rust | Fixes / Rust | Speedup |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `masked_softmax_attention` | ML | 148 | 2,292 | 210 | 15.5x | 1.4x | 10.92x |
| `pratt_parser_and_folding` | general | 148 | 553 | 371 | 3.7x | 2.5x | 1.49x |
| `filtered_cosine_top_k` | ML | 130 | 490 | 425 | 3.8x | 3.3x | 1.15x |
| `shard_placement_planner` | ML | 97 | 622 | 339 | 6.4x | 3.5x | 1.83x |
| `spelling_corrector` | general | 132 | 384 | 459 | 2.9x | 3.5x | 0.84x |
| `plan_graph_executor` | ML | 163 | 3,434 | 624 | 21.0x | 3.8x | 5.51x |
| `payroll_run` | general | 120 | 952 | 529 | 7.9x | 4.4x | 1.80x |
| `http_request_head_parser` | general | 144 | 817 | 726 | 5.7x | 5.0x | 1.12x |
| `quadtree_neighbours` | general | 143 | 2,825 | 1,809 | 19.7x | 12.6x | 1.56x |
| `gradient_boosted_stumps` | ML | 132 | 12,928 | 11,671 | 97.9x | 88.3x | 1.11x |

## Compared with the public suite

| | These 10 | The suite's 70 |
| --- | ---: | ---: |
| Median against ordinary Rust, 0.19.0 | 7.2x | 10.6x |
| Median against ordinary Rust, fixes | 3.7x | 3.1x |
| Speedup of the middle program | 1.5x | 2.3x |
| Average speedup (geometric mean) | 1.9x | 3.9x |
| Programs at least 2 times faster | 2 of 10 | 37 of 70 |
| Programs at least 10 times faster | 1 of 10 | 16 of 70 |

The fixes help programs they were not tuned on, but by about half as much.
Ten programs drawn at random from the 70 have an average speedup this low about
5% of the time, and a middle speedup this low about 26% of the time. So this is
a sign of overfitting and not proof. The median ratio with the fixes could
be anywhere from about 3x to 8.5x (95% bootstrap interval).

Part of the difference is that the suite had more very slow programs to fix.
Against only the 41 suite programs that began between 2.5 and 100 times Rust,
the average speedup is 3.2x, still above 1.9x.

## Checks and limits

- `hash_join`, `option_prices`, `word_counts` and `json_typed` were rerun here
  on both compilers, 3 runs each. Their gains are close to the suite's figures,
  so this build and machine are comparable.
- The container was noisy. Single runs of one version differ by up to 1.6 times,
  so gains of 1.1x to 1.2x here may be nothing.
- One writer made the pool and wrote both versions of each program.

## What the slow ones show

Found after the measurement. The programs were not changed.

- `gradient_boosted_stumps`: reading a list of lists held in a class through
  `view column = data.columns[f]` is very slow. Copying the two lists first
  takes it from 11.7 s to 0.8 s with the fixes. Sorting and the method
  call are not the cause.
- `spelling_corrector` is 20% slower with the fixes than on 0.19.0. All 7 runs
  agree. Callgrind counts 5% more instructions on 300 queries. The cause is not known.
- `quadtree_neighbours` is still 12.6 times Rust. It walks a tree of nodes that
  hold lists of nodes and small copy classes. The cause is not known.
- `pratt_parser_and_folding` could not be written the natural way. Changing
  `self` inside a `match` on `self.tokens[i]` passes `aura check`, but
  `aura build` in 0.19.0 stops with "mutates locked place `self`". The fixes
  build it.

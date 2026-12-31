# Results of the second fresh check

Measured on 31 December 2026 on one 4-CPU Intel Linux container. Medians of 7
runs in turns, or one run where a version took over 10 s. A run stops after 30
minutes. `0.19.0` is the released build, `round 1` is commit `9ac04050c` and
`round 2` is commit `96c6a03b4`. The programs were frozen in commit `2bb2cdf0`
before the first Aura timing. Raw times are in [results.json](results.json).

Every run that finished gave the right answer. `bank_queue_events` on 0.19.0
did not finish; results.json marks it as `timeout`, not as a wrong answer.

| Program | Half | Rust ms | 0.19.0 ms | Round 1 ms | Round 2 ms | 0.19.0 / Rust | Round 1 / Rust | Round 2 / Rust | Round 2 gain |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `einsum_contraction_order` | ML | 208 | 514 | 363 | 354 | 2.5x | 1.8x | 1.7x | 1.03x |
| `pipeline_stage_partition` | ML | 162 | 1,226 | 475 | 413 | 7.5x | 2.9x | 2.5x | 1.15x |
| `knowledge_graph_rules` | ML | 113 | 908,102 | 409 | 291 | 8,036x | 3.6x | 2.6x | 1.40x |
| `stream_reassembly` | general | 193 | 719 | 524 | 520 | 3.7x | 2.7x | 2.7x | 1.01x |
| `stratified_group_split` | ML | 114 | 3,303 | 716 | 386 | 29.1x | 6.3x | 3.4x | 1.86x |
| `recurring_calendar` | general | 130 | 1,551 | 812 | 455 | 11.9x | 6.2x | 3.5x | 1.79x |
| `base32_with_checksum` | general | 212 | 1,079 | 1,049 | 825 | 5.1x | 5.0x | 3.9x | 1.27x |
| `type_unification` | general | 173 | 2,502 | 2,015 | 1,758 | 14.5x | 11.7x | 10.2x | 1.15x |
| `bank_queue_events` | general | 158 | >1,800,000 | 10,165 | 9,653 | >11,421x | 64.5x | 61.2x | 1.05x |
| `semantic_response_cache` | ML | 163 | 393,275 | 10,518 | 13,900 | 2,414x | 64.6x | 85.3x | 0.76x |

## Compared with the public suite

The suite's figures are for `0980e37b`, an earlier commit of round 2.

| | These 10 | The suite's 70 |
| --- | ---: | ---: |
| Median against ordinary Rust, 0.19.0 | 13.2x | 10.6x |
| Median against ordinary Rust, round 1 | 5.6x | 3.1x |
| Median against ordinary Rust, round 2 | 3.4x | 2.4x |
| Round 2's gain over round 1, middle program | 1.15x | 1.01x |
| Round 2's gain over round 1, average (geometric mean) | 1.20x | 1.36x |
| Round 1's gain over 0.19.0, middle program | 2.3x | 2.3x |
| Round 1's gain over 0.19.0, average (geometric mean) | 7.8x or more | 3.9x |
| Over 10 times ordinary Rust, round 2 | 3 of 10 | 5 of 70 |

**Round 2 shows no sign of overfitting.** Ten programs drawn at random from the
70 have an average gain this low 36% of the time. The suite's average comes
from a few large gains: only 17 of its 70 programs gained 10% or more, and 6 of
these 10 did.

**The distance to Rust is still larger on new programs:** 3.4x against 2.4x. With
ten programs the median could be anywhere from 2.6x to 32x (95% bootstrap
interval), so 3.4x is a rough figure.

The first trial found that round 1 helped new programs about half as much as the
suite. That does not repeat here: the middle gain is the same, and the average
is higher because three of these programs were thousands of times slower than
Rust on 0.19.0. Each check has only ten programs, so neither settles it alone.

## Repeated timings

`semantic_response_cache` was timed once for each version because it is slow, and
so was `bank_queue_events` on round 1. Both were run three more times on rounds 1
and 2 after the measurement. The table above
keeps the first timings.

| Program | Round 1 ms | Round 2 ms |
| --- | ---: | ---: |
| `semantic_response_cache` | 11,861, 11,723, 11,405 | 11,982, 11,951, 12,061 |
| `bank_queue_events` | 10,586, 11,538, 10,018 | 7,096, 7,162, 7,931 |

So round 2 is about 2% slower on the first, not 32%, and about 1.5 times faster
on the second. With the middle of these repeats, round 2's average gain is 1.28x.

## Limits

- The container was noisy. Runs of one version differ by up to 1.7 times, so gains
  of 1.1x to 1.2x on one program may be nothing.
- One writer made the pool and wrote both versions of each program. What the
  writer knew is in the [README](README.md).

## What the slow ones show

Found after the measurement with small changed copies. The programs were not changed.

- `semantic_response_cache` (85x). A method scans a list of objects that it
  reached with `match mut self.tenants.lookup(name)`. Moving the same loop into
  a function that takes the list takes 30,000 requests from 3.0 s to 1.2 s with
  round 2, which is still far from Rust. Reading the vector through
  `view stored = entries[i].vector` inside that `match` takes 30 s.
- `bank_queue_events` (61x). A heap of objects with a hand-written `Ord` and an
  enum field costs about 4.5 microseconds for one push and pop. A heap of
  objects with two number fields and a derived `Ord` costs about 0.2. Which of
  the two differences matters was not tested.
- `type_unification` (10x) copies and rebuilds small trees of enums. The cause was
  not looked for.
- In 0.19.0, `f() + values + [0] * 6` passes `aura check`, then stops with
  `AU4001: unsupported + operands list and list`, in `aura run` too.
  Both rounds give the right list.
- In 0.19.0 and round 2, `CONSTANT[day].clone()` is refused with "unknown type `day`" when
  `CONSTANT` is a module constant and `day` is a loop variable.
- `type_unification` takes about 10 minutes to build with 0.19.0, with other
  builds running, and about 1 minute with either round.

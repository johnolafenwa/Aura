# Rust Comparison Suite

Started `benchmarks/rust_suite`: the pass bar, `scripts/bench-rust-suite.py`,
34 well-known programs, 34 wide-coverage programs and 2 large applications. The
bar was committed before anything was timed.

## Growing to 500 Programs

The suite now has three groups: feature tests, known real programs and fresh
programs. ADR-0381 has the rules. Entries can live in `parts/*.json`, so several
branches can add programs at once. Two suites that share a Cargo target
directory must not share its folder: Cargo took one suite's binary for the
other's, so the runner gives each its own.

## Wrong Results

A finished program can read wrong memory in 0.19.0. This prints a different
large number on each run, and `aura run` prints 10:

```aura
enum Limits:
    None
    Whole(low: int64)

class Chunk:
    offset: int64
    limits: Limits

class Group:
    chunks: list[Chunk]

def total(groups: list[Group]) -> int64:
    mut sum = 0
    for group in groups:
        for chunk in group.chunks:
            sum += chunk.offset
    return sum

def main():
    mut chunks: list[Chunk] = []
    for i in range(5):
        chunks.append(Chunk(offset=i, limits=Limits.Whole(i)))
    print(total([Group(chunks=chunks)]))
```

With `view group = groups[i]` in place of the outer loop it is right. All 70
programs print the same line as Rust at the check size.

## Defects Found

`match mut totals.lookup(row[1])`, where `row` is a list inside a list,
passes `aura check` in 0.19.0 and then fails:

```aura
def main():
    rows = [["h", "x"], ["a", "bc"]]
    mut t: dict[str, int64] = {}
    for r in rows:
        match mut t.lookup(r[1]):
            case Lookup.Found(v):
                v += 1
            case Lookup.Missing:
                t[r[1].clone()] = 1
    print(f"{t.len()}")
```

`aura run` says ``cannot move nested MIR place `%t2.1` from a non-instance
value`` (AU4001), and `aura build` says ``direct backend does not know field
`1` on `list[str]` `` (AU2999). Naming the key first with `view key = r[1]`
works, and `csv_report` does that. Not fixed here.

## Where the Time Goes

Single runs of cut-down copies, built with `--no-verify`:

- `hash_join` takes 3,771 ms. With a plain `int64` as the dictionary's value
  in place of an `(int64, int64)` tuple it takes 903 ms. Updating a tuple held
  in a dictionary is the largest cost found.
- With no second dictionary at all it still takes 739 ms, against 203 ms for
  the whole of ordinary Rust.
- `csv_report` takes 1,300 ms. Making the text takes 94 ms, and with
  `csv.parse` added 1,020 ms, so the standard `csv` module is most of it.

The 17 programs added next show more causes. The first three come from small
probes, the others are not pinned down.

- Matching an enum copies a list held inside it. 2,000 reads of one element
  take 0.3 s from a list of 2,000 and 1.4 s from a list of 8,000. This hits
  `rhai_script`.
- Inserting into a dictionary of classes that is a class field copies the
  dictionary. 2,000, 4,000 and 8,000 inserts take 0.33, 1.2 and 5.2 s.
  `redb_store`, `tantivy_search` and `axum_json` have this shape.
- A `Heap` of a class with a derived order takes 0.48 s for 8,000 pushes and
  pops, against 9 ms for `Heap[int64]`. This hits `petgraph_dijkstra`.
- `rapier_pyramid` updates a class that holds a list of copy classes.
- `rayon_nbody` reads `Array` elements in its inner loop.

The 15 text and data programs show these. "In the program" means that only
this was changed in a copy of the whole program.

- `wrapping_add` and `wrapping_sub` box their numbers. A million calls take
  126 ms, against 4 ms for `+`. In the program, `blake3_hash` falls from 63 s
  to 1.2 s without them. `image_qoi` has it too.
- `enumerate` over a list boxes every element and a tuple. A million steps take
  469 ms, against 4 ms with an index. In the program, `grep_literal` falls from
  1,754 to 292 ms. Eight programs use it.
- Reading JSON into classes takes 71 ms for 1,000 small messages, against 5 ms
  for plain JSON values. This hits `json_typed` and `json_points`.
- Changing a class value in a dictionary, or using a tuple as its key, is slow:
  300,000 updates take 347 ms with both and 11 ms with integers. This hits
  `table_group` and `table_join`.
- `dict.get` copies the whole value. This hits `template_page`.
- Passing on a slice costs twice as much as a list and a position. This hits
  `markdown_html`.
- Reading a list that is a field of a class in a list takes 81 ms or more for a
  million reads, against 4 ms for a local list. This probably hits
  `image_resize`.

The 34 wide-coverage programs show these:

- Changing a `Deque`, a `SortedMap` or a list of classes inside an object takes
  time in proportion to its size. A push and pop takes 9 us with 100 elements
  and 43 us with 1,600. `mark_sweep` and `room_bookings` did not finish in 30
  minutes, and `request_window` takes 80 s.
- Reading a tree of `indirect Node | None` copies the subtree at each level.
  `score_tree` did not finish in 30 minutes.
- A `mut` loop over a list in a class field takes up to 330 ns an element. In the
  program, `photo_turn` falls from 27 to 0.3 s with an index.
- `[value] * n` takes 60 to 70 ns an element. In the program, `prime_sieve`
  falls from 15.6 to 0.8 s without it.
- uint128 arithmetic takes 230 ns or more an operation (`miller_rabin`).
- `math.sqrt`, `sin`, `cos`, `exp` and `log` take about 115 ns a call
  (`option_prices`).
- A trait call takes about 300 ns when a list holds two classes, and tuples of
  floats in a list take 190 ns to read (`shape_scene`).
- Sorting classes takes 500 ns an element with `key=` (`order_sort`).
- Smaller: a generator that yields a class, a call to a `def` kept in a class,
  and returning a tuple.

The two large applications add these:

- Adding to a list inside an enum payload copies the list each time: 40,000
  additions take 282 ms, against 0.2 ms for a list in a class.
- int128 is boxed like uint128. It is most of the cost of bit packing.
- `ensures len(x) == len(old(x))` copies the list on every call, even when it is
  proved.
- A `list[uint8]` made with `[0] * n` stays boxed, so copying a page takes 77 us
  against 0.25.
- Reading an enum field of a class in a list takes 100 ns, against 3 ns for an
  integer. This hits the SQL parser.

Fixing these is speed work, done elsewhere.

## Methods Compared

Every program was read for whether Rust wins by a better method.

- `rapier_pyramid`, `tantivy_search` and `redb_store` did use other methods.
  Their ordinary Rust now does what the Aura version does. That Rust takes
  297, 72 and 61 ms, so the method explains little of the gap.
- `petgraph_dijkstra` keeps distances in a list in Aura and in a hash map in
  petgraph, which favors Aura. Both use a binary heap.
- `rhai_script` walks a tree on both sides. Aura turns names into slots first.
- `axum_json` reads HTTP by hand in Aura, and hyper does more checks.

- Six text and data programs had a crate as ordinary Rust, and now have the
  same method as Aura. The benchmark README names them.
- `grep_tree` starts 16 tasks in Aura and one thread per CPU in Rust. Four
  other programs split work in 4 parts. Aura cannot ask for the number of
  CPUs, so settle this before measuring on larger machines.

Polars was planned as the expert for tables. `hashbrown` was faster in both
table programs, and Polars brings in a `quick-xml` with open advisories.

## More Defects

Each passes or gets past `aura check` and then fails or stalls in
`aura build` 0.19.0. The programs use the nearest form that builds.

- Passing an element of a list on as `mut` inside a `match` on a `mut` enum
  fails with AU3002, "invalid MIR payload projection".
- `for k in range(items[0].points.len())` with a write to
  `items[0].points[k]` in the body fails with AU2999, "overlaps active shared
  loan".
- `(1.0 - 0.75) + x` with a float32 `x` fails with AU2002, "assigns untyped
  local".
- Build time doubles or more with each variant that holds `indirect` the enum
  itself: 2.1, 3.9 and 10.3 s for 7, 8 and 9 variants.
- `lines[0] != "" and lines[0].starts_with("- ")` fails with AU2999, "ends
  inactive loan".
- An enum called `Node` fails with AU2999, "declares both class and enum".
- `[value] * n` without a written type gets the wrong type. An index write
  crashes the compiler, a field read fails with AU2999, and a comprehension
  over it fails at run time with AU4001.
- A list of a class with a `def` field that starts with an element and then
  grows fails with AU2999.
- `.abs()` on the `Complex` of a `mut` loop leaks about 32 bytes a call.
- Three nested loops over a `list[list[float64]]` take 5 s to build, mostly in
  the proof step.
- A view of a class in a dictionary, left by an early return or a failing `try`,
  makes the finished program panic when it ends (AU4001).
- `match mut column.cells` on a `mut` parameter fails with AU3002, and works in a
  `mut self` method.
- `for i in range(p.pages[r].count())` fails with AU2999 when the body changes
  `p`.
- An index narrowed from `int64 | None` fails in a view, with "unsupported value
  coercion".
- A constant imported by name fails outside the main module, with "does not know
  local". `module.NAME` works.

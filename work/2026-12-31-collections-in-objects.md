# Collections in Objects

A second round on objects inside objects. The first is
[Nested objects](2026-12-31-nested-objects.md). See
[ADR-0426](../architecture_docs/decisions/0426-collections-in-objects-are-read-where-they-lie.md).

It started from ten programs that nobody had tuned the compiler for. The speed
work of the week had helped them about half as much as the programs of the
suite. The profile showed one general cause, not ten: a list, text or Array
that lies in an object was copied or counted for each access.

## Measurements

On a shared x86-64 Linux host. "Before" is the second speed branch.

| Access | Before | After |
|---|---:|---:|
| `rows[i]`, a view of a list in an object | 75 to 129 ns | 1.6 ns |
| The same for a list in a dictionary | 575 to 716 ns | 1.9 ns |
| `items[i].name.len()` | 240 to 577 ns | 7 ns |
| `jobs[i].inner.name.len()` | 1,000 ns | 50 ns |
| `d["k"].id` | 260 ns | 26 ns |
| `children[i].method(point, x)` | 321 ns | 7 ns |
| `self.table[7, :] += row`, 10,000 rows | 214 us | 0.7 us |
| The same in a list or a dictionary | 200 to 310 us | 0.9 to 1.4 us |

The fresh programs, in seconds of processor time, best of three runs with other
work on the machine:

| Program | Before | After | Rust |
|---|---:|---:|---:|
| Gradient boosted stumps | 0.484 | 0.294 | 0.190 |
| Quadtree neighbours | 2.045 | 0.838 | 0.191 |
| Spelling corrector | 0.827 | 0.710 | 0.215 |
| Payroll run | 0.456 | 0.404 | 0.151 |
| Plan graph executor | 0.787 | 0.631 | 0.220 |
| Shard placement planner | 0.572 | 0.571 | 0.132 |
| Filtered cosine top k | 0.594 | 0.581 | 0.189 |
| HTTP request head parser | 1.113 | 1.180 | 0.150 |
| Pratt parser | 0.502 | 0.551 | 0.186 |

The last two run the same number of instructions as before, so the difference
is noise. The spelling corrector was 10 to 20% slower on the second speed branch
than in 0.19.0. The new text table of a dictionary makes a found word faster and
a missing word about 5 ns slower, and nearly all words this program looks up
are missing. A shorter lookup path takes back part of it.

## Defects Found

- `table[1, :] += row` moved a local `row`, so a second use passed `aura check`
  and failed to build. Also in 0.19.0.
- `tables[0][1, :] += row` failed in `aura run`, for an Array in a list element
  or a dictionary entry. Also in 0.19.0.
- A debug build of the compiler stopped at `d.pair[0][i]` where the tuple holds
  a list.

## Left

- `d.pair[0][i]` without a view takes 300 to 400 ns, and `d.table["b"][i]`
  about 100 ns.
- The first reads of a list of objects that hold text take 100 to 160 ns each.
- Arithmetic on short Array rows takes 0.5 to 1 us for each row, in objects and
  in locals alike. Most of it is the call and the new Array.

## Lists of objects in a dictionary's entry

`match mut self.tenants.lookup(name)` followed by a scan of the list it finds
was 85 times slower than Rust in a response cache of the second fresh check.
Every use of the list walked to the entry again. ADR-0394 holds the entry's
value in a local, which removed the walks, but each `entries[i].expires` still
copied the whole object, because the read went through a counted copy of the
local. Now:

- a read of a held entry names the local itself (`read_in_place` in
  `native_codegen_entry_boxes.rs`);
- a loan that only reads its entry is held too when the entry is a list of
  objects and nothing named while the loan lives may lead to the dictionary, by
  its type. A dictionary that another thread may read gives a copy instead;
- a `view mut` of a collection in a field reads it where the field keeps it.

A copied view that a `try` left with an error was never freed. That is fixed.

| Shape, 3 million reads of one field | Before | After |
| --- | ---: | ---: |
| `match mut self.items.lookup(k)` | not timed | 4 ms |
| `match self.items.lookup(k)` | 491 ms | 3 ms |
| `view mut entries = self.direct` | 916 ms | 7 ms |

`semantic_response_cache` with 30,000 requests takes 0.11 s, from 3.0 s. Rust
takes 0.034 s.

## Objects in an optional field, and Arrays in a list

Two copies the first large machine-learning programs showed:

- `self.graph.add(x)` with `graph: Graph | None` read the object out of the
  optional for the call, so the field and the call each held it, and the
  first change to a list in it copied the list. The inline-lend pass now
  lends the payload: the whole optional leaves its slot for the call and
  goes back after it. It does so for a method call, a `mut` argument, an
  operation on a collection in the payload (`self.graph.layers.append(x)`),
  the payload of `match mut`, and an element a loan selects. Where a drop
  hook or a caller could see the empty slot after a failure, a copy is lent
  as before, so what they see does not change. The other names in the call
  may name other fields of the holder, never the optional itself.
- `first(self.keys[i])` with `keys: list[Array[float32]]` copied the Array.
  A read-only element loan moves a list's elements into boxes when a read of
  one would copy it whole, but it did not count Arrays among those.

In a debug build, 2,000 calls on an object with a list of 20,000 integers,
and 100,000 calls that pass an Array of 64 by 256, in milliseconds:

| Shape | Before | After |
| --- | ---: | ---: |
| `mut` argument | 65 | 1 |
| Append to a list in the object | 63 | 0 |
| Write to an element of that list | 28 | 1 |
| Method on the optional of a loop element | 73 | 15 |
| Array from a local list | 197 | 1 |
| Array from a list in a field of `self` | 251 | 4 |

Fixtures: `optional_objects_changed_in_place`, `array_elements_as_arguments`.

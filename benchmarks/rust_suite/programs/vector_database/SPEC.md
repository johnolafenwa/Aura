# Vector Database Specification

A vector database in one directory: collections of points with a vector and
named payload fields, exact and approximate search, filters, a small query
language, a write-ahead log and snapshots. This file is the only source for
each version. Two versions that follow it print the same bytes and write the
same files.

All code here is written for the suite. It copies no other project.

## 1. Command Line

```text
vector_database <points> <dims> <queries> <dir>    the benchmark of section 11, then its result line
vector_database script <file> <dir>                run a script (section 6)
```

`<dir>` exists and holds the store: `snapshot.vdb` and `wal.log`. `script`
opens the store there, which is new when there are no files, and runs the
statements. The exit status is 0 whatever the statements do. When the store
cannot be opened at the start, it prints `error: <code>` and exits with 1.

`<points>` is 1 to 10,000,000, `<dims>` 2 to 2,048 and `<queries>` 1 to
1,000,000. Other arguments print a line that starts with `error: ` and exit
with 1.

## 2. Payload Types

| Type | Values | Text form |
| --- | --- | --- |
| `int` | signed 64-bit | `-12` |
| `bool` | | `true`, `false` |
| `text` | UTF-8 | in double quotes, with `\"`, `\\`, `\n` and `\t` for the quote, the backslash, the line feed and the tab |
| `tags` | a set of texts | `["a", "b"]`, each once, in ascending order; `[]` when empty |

Every field has one type and any value may be null, which prints `null`. Text
compares by bytes.

## 3. Vectors And Distances

No floating-point number is needed anywhere. All results follow from integers.

**Input.** A component is a decimal number with at most three digits after the
point, from -1000 to 1000. It stands for a count of thousandths, `x`, so
`-1.5` is -1500.

**Rounded division.** `rdiv(a, b)` with `b > 0` is `a / b` rounded to the
nearest integer, halves away from zero. `isqrt(n)` is the largest integer whose
square is at most `n`.

**Stored form.** A collection with metric `l2` or `dot` stores the counts `x`.
A collection with metric `cosine` stores unit vectors in millionths: with
`N` the sum of the squares of the counts and `r = isqrt(4096 * N)`, each
component is `rdiv(x * 64000000, r)`. A vector whose components are all 0 is
error `zero vector` there. Queries go through the same step. Every stored
component is within -1000000 and 1000000.

**Keys.** Vectors are ranked by an integer key. Smaller is closer.

| Metric | Key of `a` and `b` | Printed score |
| --- | --- | --- |
| `l2` | sum of `(a - b)^2` | `isqrt(key)` as thousandths, three digits after the point |
| `dot` | minus the sum of `a * b` | minus the key as millionths, six digits after the point |
| `cosine` | minus the sum of `a * b` | `rdiv(-key, 1000000)` as millionths, six digits after the point |

A key fits a signed 64-bit integer. A score of zero has no sign. A score below
zero has a `-`, also when it starts with `0.`.

**Order.** A point is compared with others by its key, then by its id, then by
its slot (section 4). "Closest" and "smallest" below mean the first in this
order.

## 4. Points And Slots

A point has an id from 0 to 2^63 - 1, a vector and a value for each field. A
collection keeps points in numbered slots, 0 first. A new point always takes a
new slot at the end. A point that is deleted or replaced leaves its slot
**dead**: its payload becomes all null, its vector and id stay, and it is
in no result. The other slots are live. At most one live slot has a given id.

`compact` gives the live points the slots 0, 1, 2 and so on in ascending order
of id, drops the dead ones, and builds each index and the quantizer that the
collection has again, as if they were created now with the same options.

## 5. Indexes

A search never depends on how an index is stored, only on the steps below. An
index covers the live slots at the moment it is created, in ascending order of
slot, and each point that is added later.

### Field Index

For each value of the field, the live points that have it. For `tags`, for each
tag, the points whose set holds it. Nulls are not in it. It changes only which
plan is chosen (section 7), never a filter's meaning.

### Quantizer

`scale` is the largest absolute value of all components of the live vectors at
the moment it is built, and at least 1. The code of a component `x` is
`rdiv(x * 127, scale)`, cut to the range -127 to 127. `scale` stays as it is
for points that are added later. The **code key** of two vectors is their key
from section 3, computed on codes.

### IVF

Options `lists` (1 to 65,536) and `rounds` (0 to 50). All comparisons with
centres in the build use the sum of squared differences, for every metric, and
the lowest centre number wins a tie.

1. `L` is the list of live slots, `n` its length and `k = min(lists, n)`.
2. Centre `i` is the vector of `L[i * n // k]`.
3. The sample has `s = min(n, 64 * k)` slots: number `j` is `L[j * n // s]`.
4. `rounds` times: assign each vector of the sample to its closest centre. Then
   each centre that has vectors becomes their mean: each component is `rdiv`
   of the sum and the count.
5. Each live slot goes to the list of its closest centre.

A point that is added later goes to the list of its closest centre. If there
is no centre yet, its vector becomes the first one, and `k` is 1. A slot that
dies leaves its list. A list keeps its slots in ascending order.

### HNSW

Options `m` (2 to 64), `ef` (1 to 1,000) and `seed` (1 to 2147483646). The
index has a generator, `state = state * 48271 % 2147483647`, which starts from
`seed` and gives the new state. Each slot in the index is a node with a list of
links for each of its layers, layer 0 first. `limit(0) = 2 * m`, and
`limit(layer) = m` above. A dead slot stays a node and is used like any other,
but is in no result.

To add slot `s`:

```text
height = 0
while height < 15 and next() % m == 0: height += 1
give s height + 1 empty link lists
if it is the first node: entry = s, top = height, done
at = entry
for layer = top down to height + 1: at = greedy(s, at, layer)
for layer = min(height, top) down to 0:
    found = walk(s, at, ef, layer)
    for c in choose(found, m), in order:
        append c to links(s, layer)
        append s to links(c, layer)
        if links(c, layer) has more than limit(layer) entries:
            links(c, layer) = choose(the links of c, closest to c first, limit(layer))
    at = found[0]
if height > top: top = height, entry = s
```

- `greedy(q, at, layer)`: take the closest to `q` of `at` and all its links on
  the layer. If that is `at`, give it. Otherwise repeat from there.
- `walk(q, at, width, layer)`: `waiting` and `best` both hold `at` at first, and
  `at` is seen. Take the closest entry of `waiting` out. Stop if there is none,
  or if `best` has `width` entries and this one is farther than the last of
  them. For each of its links on the layer that was not seen: mark it seen, and
  if `best` has fewer than `width` entries or it is closer than the last of
  them, add it to `waiting` and to `best`, which then drops its last entry if it
  has more than `width`. Go on with the next entry of `waiting`. The result is
  `best`, closest first.
- `choose(found, count)`: go through `found` in order, and stop when `count` are
  chosen. Choose `c` unless some chosen `d` has a key with `c` that is smaller
  than the key of `c` that `found` is ordered by.

To search for `q` with `width` and a filter: nothing if there is no node. `at =
entry`, then `greedy` on the layers `top` down to 1, then a `walk` on layer 0
in which only live points that match the filter enter `best`. All others enter
`waiting` by the same rule and lead on to their links. `at` enters `best` only
if it matches too.

## 6. The Language

A script is statements, each ended by `;`. Spaces, tabs, `\r` and `\n` separate
tokens. `#` starts a comment to the end of the line. Keywords and names are
case-sensitive. A name is an ASCII letter or `_`, then letters, digits and `_`,
at most 100 of them, or it is error `range`. Any name that is not one of `and
or not in between is has null true false` may be a collection or a field,
except that no field is called `id`. Text is in double quotes with the escapes
of section 2 and cannot hold a line break: an unclosed text ends with its line
and is error `syntax`. A number is digits, and an optional point with one to
three digits. A `-` in front is a token of its own.

```text
create collection name dim <int> metric l2|dot|cosine [fields (name type, ...)] ;
drop collection name ;
create index on name (field) ;
create index on name using hnsw [(option = <int>, ...)] ;        defaults m = 8, ef = 40, seed = 1
create index on name using ivf [(option = <int>, ...)] ;         defaults lists = 16, rounds = 4
create index on name using quantized ;
drop index on name (field) ;
drop index on name using hnsw|ivf|quantized ;
insert into name point, ... ;
upsert into name point, ... ;
update name set field = value, ... [where filter] ;
delete from name [where filter] ;
get name <int> ;
count name [where filter] ;
search name near target, ... limit <int> [where filter] [using method] [option <int>]... [select * | select name, ...] ;
explain search ... ;
stats name ;
collections ;
compact name ;
checkpoint ;
reopen ;
tear <int> ;
damage "file" <int> ;

point:   <int> vector [{ name : value, ... }]
target:  vector | id <int>
vector:  [ [-]number, ... ]
value:   [-]<int> | true | false | null | "text" | [ "text", ... ] | [ ]
method:  exact | quantized | ivf | hnsw | filter
option of a search:  ef | probe | oversample
filter:  or, then and, then not, then one of
           name == value    != < <= > >=
           name [not] in (value, ...)
           name [not] between value and value
           name is [not] null
           tags_field has "text"
           ( filter )
```

`or` is the loosest. In a filter `id` names the point's id, an `int` that is
never null.

**Filters.** The left side is a field or `id`, and the values have its type.
`null` is not a value there. `bool` takes `==` and `!=` and `in`; `tags` takes
only `has` and `is`; `has` takes only `tags`. Anything else is error `type`.
Every test of a null field is false, `!=` too, except `is null`. `not` turns
true and false around, so `not price > 5` holds for a null price. `not in` and
`not between` mean `not (... in ...)` and `not (... between ...)`.

**Values.** An `int` outside 64 bits is error `range`. A field that is not
given in a point is null. A field that is given twice in one point or one `set`
is error `duplicate`.

### What Statements Do And Print

| Statement | Prints |
| --- | --- |
| `create`, `drop` | `ok` |
| `insert` | `inserted=<n>` |
| `upsert` | `inserted=<n> updated=<n>`: new ids and ids that were there |
| `update` | `updated=<n>`: the points that match |
| `delete` | `deleted=<n>` |
| `get` | `<id> vector=[<components>] <field>=<value> ...`, every field in order |
| `count` | `count=<n>` |
| `search` | see below |
| `explain search` | `plan=<method> estimate=<n> points=<live>`, with `estimate=-` when unknown |
| `stats` | see below |
| `collections` | `<name> points=<live>` for each in ascending order, or `no collections` |
| `compact` | `slots=<n>` after it |
| `checkpoint` | `bytes=<size of snapshot.vdb>` |
| `reopen` | `records=<n> dropped=<bytes>` (section 9) |
| `tear`, `damage` | `ok` |

- `insert` of an id that is live is error `duplicate id`. So is one id twice in
  one `insert` or `upsert`. Points are added in the order that they are given.
- `upsert` of a live id replaces the whole point: the old slot dies, then the
  new one is added.
- `update` changes payload fields in place. Slots and vectors stay.
- `get` prints components joined by `, `, as thousandths with three digits after
  the point, or for `cosine` as millionths with six. An id that is not live is
  error `no such point`.
- `compact` is a change like the others. `checkpoint` is in section 9.
- `reopen` drops everything in memory and opens the store again, as a new
  process would. `tear n` cuts the last `n` bytes off `wal.log`, or all if it has
  fewer. `damage "f" n` replaces byte `n` of that file in the directory by its
  bitwise complement, and is error `io` when there is no such file or byte. These two
  change only the file and are there for tests.

**search.** `limit` is 1 to 10,000. `ef` is 1 to 10,000, default 64. `probe` is
1 to 65,536, default 4. `oversample` is 1 to 100, default 4. An option may be
given for a method that does not use it; twice is error `duplicate`. `id <n>` as
a target takes the stored vector of that point, or error `no such point`. With
more than one target, `query <i>` is printed before the results of each,
counted from 0. For each point found, closest first:

```text
<id> score=<score>[ <field>=<value>]...
```

with the fields that `select` names, or all for `*`. `no results` stands for
an empty result.

**stats** prints one line for the collection, one for each field, and one for
each of the other three that exists, in this order:

```text
collection=<name> dim=<d> metric=<metric> points=<live> dead=<dead slots>
field=<name> type=<type> nulls=<live points without a value>[ values=<n>]
hnsw m=<m> ef=<ef> nodes=<n> top=<top> links=<total length of the link lists of layer 0>
ivf lists=<k> rounds=<rounds> largest=<length of the longest list>
quantized scale=<scale>
```

`values` is there for an indexed field: the number of different values, or
tags, that live points have. `top` is 0 and `largest` 0 when there is nothing.

### Errors

An error prints `error: <code>` in place of the statement's output, and the
script goes on. A statement that fails changes nothing and writes nothing to
the log.

| Code | When |
| --- | --- |
| `syntax` | the statement does not follow the grammar |
| `no such collection`, `no such field`, `no such point` | |
| `no such index` | a dropped index, or one that `using` names, is not there; also `using filter` without a known estimate |
| `exists` | a collection or an index is already there |
| `duplicate` | a name twice in one list of fields, assignments or options, or in `select`; also a field called `id` |
| `duplicate id` | see `insert` |
| `dimension` | a vector has the wrong number of components |
| `zero vector` | section 3 |
| `type` | a value or an operator does not fit the field's type; also a type or metric that does not exist |
| `range` | a number is outside its limits. A collection has a `dim` of 1 to 2,048 and at most 64 fields |
| `corrupt`, `io` | section 9 |
| `closed` | the last `reopen` failed |

A script that cannot be split into tokens prints one error for the statement and
continues after the next `;` outside a text and outside a comment. An option
name that the index does not have is `syntax`. After a failed `reopen` every
statement but `reopen`, `tear` and `damage` that parses is error `closed`. When
a statement has several mistakes, which one is reported is not specified.

## 7. Plans

The **estimate** of a filter is the number of live points that match it, or a
bound for it, when indexes can tell. Otherwise it is unknown.

- `==`, `<`, `<=`, `>`, `>=`, `in`, `between` and `has` on an indexed field: the
  exact number of live points that match. For `bool` only `==` and `in`.
- `id == n` and `id in (...)`: the number of live points with these ids.
- `a and b`: the smaller known estimate of the two, unknown if neither is known.
- `a or b`: the sum, unknown if either is unknown.
- everything else, also `!=`, `is null`, `not`, `not in` and `not between`, and
  the other tests of `id`: unknown.

`in` with a value twice counts it once. `a and b and c` is `(a and b) and c`,
and `or` in the same way.

Without `using`, a search with a filter whose estimate is known and at most
`max(10 * limit, live // 20)` uses `filter`. Otherwise it uses the first of
`hnsw`, `ivf` and `quantized` that the collection has, and else `exact`.
`using` replaces the choice.

## 8. Methods

Every method gives at most `limit` live points that match the filter, in the
order of section 3 by the exact key.

- **exact** and **filter** give the closest of all matching live points. `filter`
  takes them from the indexes that gave the estimate and tests the whole filter
  on each.
- **quantized**: rank all matching live points by code key, id and slot, keep the
  first `limit * oversample`, compute their exact keys, and give the first
  `limit` by those.
- **ivf**: order the lists by the exact key of the query and the centre, then by
  number. Read them in that order. Before each list, stop if `probe` lists were
  read and they held at least `limit` matching points. Give the closest of the
  matching points that were read. If the collection has a quantizer, rank
  these points as `quantized` does instead.
- **hnsw**: the search of section 5 with `width = max(ef, limit)`, then the
  first `limit`.

## 9. Files

All integers are little-endian. `u8`, `u16` and `u32` are unsigned and `i32` is
signed. A **varint** has seven bits a byte, low bits first, the high bit set on
all but the last. **Zigzag** maps `v` to `(v << 1) ^ (v >> 63)`. A **string** is a
varint byte length and the bytes. **Bits** are packed eight to a byte, lowest
first, and the last byte is padded with zeros. CRC-32 is the common one:
reflected polynomial `EDB88320`, initial value and final XOR all ones. A
**vector** is its stored components, each an `i32`.

### Values

One byte, then the contents: 0 null; 1 an `int` as a zigzag varint; 2 `false`;
3 `true`; 4 a `text` as a string; 5 `tags` as a varint count and the strings in
ascending order.

### The Log

`wal.log` is the 8 bytes `VDBWAL01`, the epoch (`u32`), and records. A record is
the length of its body (`u32`), the CRC-32 of its body (`u32`) and the body. A
body is an operation code (`u8`), the collection's name (string), and:

| Code | Operation | Contents |
| ---: | --- | --- |
| 1 | create collection | dim (`u16`), metric (`u8`: 1 `l2`, 2 `dot`, 3 `cosine`), the number of fields (varint), then for each its name (string) and type (`u8`: 1 `int`, 2 `bool`, 3 `text`, 4 `tags`) |
| 2 | drop collection | |
| 3 | create field index | field number from 0 (varint) |
| 4 | create hnsw | `m`, `ef`, `seed` (varints) |
| 5 | create ivf | `lists`, `rounds` (varints) |
| 6 | create quantized | |
| 7 | drop index | `u8`: 0 field, then its number (varint); 1 hnsw; 2 ivf; 3 quantized |
| 8 | put points | count (varint), then for each point in order: id (varint), vector, a value for each field in order |
| 9 | set fields | count of assignments (varint), for each in the order given: field number (varint) and value; then the ids |
| 10 | delete points | the ids |
| 11 | compact | |

The ids are a varint count, then in ascending order the first id and each
difference from the id before it, as varints. `insert` and `upsert` both log
operation 8.

A statement that succeeds and changes the store appends one record before it
takes effect. An `update` or `delete` that matches no point appends none. The
record is handed to the operating system before the statement's output is
printed. It need not be synced to the disk.

### The Snapshot

`snapshot.vdb` is the 8 bytes `VDBSNAP1`, the epoch (`u32`), the number of
collections (`u32`), a section for each collection in ascending order of name,
and the 8 bytes `VDBDONE1`, which end the file. A section is the length of its
body (`u32`), the CRC-32 of its body (`u32`) and the body, which holds:

1. the name (string), then the contents of operation 1
2. the number of slots `n` (varint)
3. `n` bits, set for a live slot
4. for each slot the difference of its id and that of the slot before, as a
   zigzag varint; the first is the id itself
5. for each slot its vector
6. for each field a column: `n` bits, set for a slot that has a value, then the
   values of those slots in order:
   - `int`: zigzag varints
   - `bool`: bits
   - `text`: a dictionary, then the position in it of each value, as a varint
   - `tags`: a dictionary, then for each value the number of its tags and their
     positions in the order of the tags, as varints

   A dictionary is a varint count and the different strings in order of first
   appearance.
7. for each field a byte, 1 if it is indexed, else 0
8. a byte, 1 if there is a quantizer, then its scale (`u32`)
9. a byte, 1 if there is an IVF index, then `lists`, `rounds` and `k` (varints),
   the `k` centres (vectors), and for each list its length (varint) and its
   slots, the first and then the differences (varints)
10. a byte, 1 if there is an HNSW index, then `m`, `ef`, `seed`, the state of the
    generator, the entry slot plus 1 or 0 if there is no node, and `top`
    (varints), and for each slot the number of its layers, 0 for a slot that is
    not a node, and for each layer the number of links and the links in order
    (varints)

### Checkpoint

First each collection whose dead slots are more than a quarter of its slots is
compacted, which is not logged. The epoch goes up by one. The snapshot is
written to `snapshot.tmp`, synced, and renamed to `snapshot.vdb`. Then `wal.log`
is replaced by an empty log with the new epoch.

### Opening

1. Remove `snapshot.tmp` if it is there.
2. Read `snapshot.vdb`. Without the file there are no collections and the
   epoch is 0. Wrong first or last bytes, a length outside the file, a wrong CRC
   or contents that do not fit the format are error `corrupt`.
3. Read `wal.log`. Without the file, with fewer than 12 bytes, or with an epoch
   below the snapshot's, write an empty log with the snapshot's epoch. The first 8 bytes wrong or a
   higher epoch is error `corrupt`.
4. Take the records in order. The log ends before the first record that is
   not whole, that has the length 0, or whose CRC is wrong. Cut the file there.
   A record with a good CRC that cannot be read or does not apply is error
   `corrupt`.
5. `records` is the number of records applied and `dropped` the number of bytes
   cut off in step 4. When step 3 writes a new log, both are 0.

Applying a record does what the statement did, so the store after opening is
the same as before, with the same slots, indexes and generator states. A file
that cannot be read or written is error `io`.

## 10. Rules For Each Version

- **Ordinary Rust** is what a competent Rust programmer writes from this file
  with the standard library and common crates. It uses the same methods as the
  Aura version: flat lists of components, one loop for each key, a heap and a
  sorted list in `walk`, sorted lists of slots in field indexes, columns for
  payloads, filters tested one slot at a time.
- **Expert Rust** may change every data structure, algorithm and dependency,
  use `unsafe` and SIMD, and use one thread. It keeps the files, the language
  and the output.
- **Aura** follows the same file in ordinary Aura with contracts.
- Every version runs on one thread. No vector index, vector database or
  embedded database library may be linked.

## 11. Benchmark

`rng()` is `state = state * 48271 % 2147483647`, starting from 4099, and gives
the new state. `step(l)` is `rng() % (2 * l + 1) - l`. `n`, `d` and `q` are the
arguments. Lists:

```text
category = [lamp, desk, chair, shelf, clock, mirror, carpet, stool, vase, frame, rug, bench]
tag = [new, sale, gift, bulk, rare, heavy, green, local]
```

First remove `snapshot.vdb`, `snapshot.tmp` and `wal.log` from the directory if
they are there, and make 64 topics, each with `d` numbers `step(600)`, one topic after the other.

`vector()` takes `t = rng() % 64` and then `d` numbers `topic[t][i] + step(450)`,
written as thousandths: an optional `-`, the whole part, a point and three
digits. A zero has no sign. They are joined by `, ` in brackets.

`point(id)` takes `v = vector()`, then `r = rng()`, and is

```text
<id> <v> {category: "<category[r % 12]>", price: <r // 12 % 10000>, stock: <r // 7 % 3 != 0>, tags: [<tags>]}
```

where the tags are `"<tag[r // 1000 % 8]>", "<tag[r // 8000 % 8]>"`, and only the
first of them when `r % 2 == 0`. `price` is `null` instead when `r % 17 == 0`.

`points(name, verb, first, count)` makes the ids `first`, `first + 1`, ... in
order, in statements `<verb> into <name> <point>, <point>, ...;` with 50 points
each, or fewer in the last. With `count = 0` there is no statement.

`filter(j)` takes `r = rng()` and is, for `j % 5`:

- 0: nothing
- 1: ` where category == "<category[r % 12]>"`
- 2: ` where price < <r % 3000 + 200> and stock == true`
- 3: ` where tags has "<tag[r % 8]>" or category in ("<category[r % 12]>", "<category[r // 12 % 12]>")`
- 4: ` where price between <r % 9000> and <r % 9000 + 60> and not stock == false`

`searches(name, count, options)` makes statements for `j = 0, 1, ...` until
`count` queries are made. Each has 8 queries, or fewer in the last:
`search <name> near <vector()>, ... limit 10<filter(j)><options> select category, price;`
with the vectors made first and the filter after them.

A statement runs as soon as it is made. Its text is not part of the output. A
version may skip writing and reading the text if nothing else changes.

1. ```text
   create collection items dim <d> metric cosine fields (category text, price int, stock bool, tags tags);
   create collection docs dim <d> metric l2 fields (category text, price int, stock bool, tags tags);
   create collection ads dim <d> metric dot fields (category text, price int, stock bool, tags tags);
   create index on items (category);
   create index on items (price);
   ```
2. `points(items, insert, 0, n // 2)`, then
   `create index on items using hnsw (m = 12, ef = 60, seed = 77);`, then
   `points(items, insert, n // 2, n - n // 2)`.
3. `points(docs, insert, 0, n)`, then
   ```text
   create index on docs using ivf (lists = <max(4, n // 100)>, rounds = 5);
   create index on docs using quantized;
   create index on docs (tags);
   ```
4. `points(ads, insert, 0, n // 4)`, then `create index on ads using quantized;`.
5. `searches(items, q, "")`, `searches(docs, q, " probe 6")`,
   `searches(ads, q // 4, "")`.
6. `checkpoint;`
7. `points(items, upsert, n - n // 20, n // 10)`, then
   ```text
   delete from items where price between 1000 and 1500;
   update items set price = 77, tags = ["moved"] where category == "vase" and stock == true;
   delete from docs where tags has "rare" and not price > 5000;
   update docs set category = "none" where price is null;
   ```
   then `points(docs, insert, n, n // 20)`, then `drop index on items (category);`.
8. `tear 3;` and `reopen;`. The last record is lost, so the category index is
   still there.
9. `searches(items, q, " ef 100")`, `searches(docs, q, " probe 6 oversample 6")`.
10. `compact docs;`, `checkpoint;`, `reopen;`, then
    ```text
    stats items;
    stats docs;
    stats ads;
    explain search items near id 1 limit 10 where price < 50 and stock == true;
    explain search docs near id <n> limit 10 where price < 50;
    count items where category == "vase" and tags has "moved";
    ```
11. Recall. For `i = 0, 1, ...` below `max(1, q // 8)`: take `v = vector()` and
    run `search items near <v> limit 10 using hnsw ef 100;` and the same with
    `using exact`, then `search docs near <v> limit 10 using ivf probe 6;` and the
    same with `using exact`. A pair adds the number of points that the exact
    search found to `wanted`, and the number of those that the other found too to
    `found`, for each collection on its own.

An `explain` whose point does not exist prints its error like any other. The recall of a
collection is `found * 10000 // wanted` ten-thousandths, printed as `0.9876`
or `1.0000`, and `0.0000` when `wanted` is 0.

`stored` is the size of `snapshot.vdb` at the end, and `files` the CRC-32 of
`snapshot.vdb` and then `wal.log` in one go. `checksum` is the 64-bit FNV-1a hash of
all that the statements of steps 1 to 11 printed: start from
14695981039346656037, and for each byte XOR it in and multiply by
1099511628211, wrapping. It prints as an unsigned decimal.

```text
vector_database points=<live points of the three collections at the end> hnsw_recall=<r> ivf_recall=<r> stored=<bytes> files=<crc> checksum=<hash>
```

## 12. Settled Cases

These follow from the text above or settle what it leaves open. Every version
does the same.

- **Tokens.** `[]` is an empty `tags` value. An empty vector is `syntax`, and so are an
  empty list of points, of `in` values or of fields. `{}` is a point without
  values. A comma at the end of a list is `syntax`. `1.2345` and `1.` are `syntax`. Statements that are
  only `;` are `syntax`, and so is a statement without its `;` at the end of the file.
- **Numbers.** `-0` is 0. An `int` may be -9223372036854775808. A number with a point is
  `syntax` where an `<int>` or a value stands. An id, an option or a `limit` has no sign.
- **Null.** `update c set f = null` is allowed. `f == null`, `f in (null)` and
  `f between null and 5` are `syntax`.
- **Ranges.** `between 5 and 1` matches nothing. Its estimate on an indexed field
  is 0.
- **Text escapes.** Any other escape is `syntax`. Bytes that are not UTF-8 are `syntax`.
- **Names.** `search`, `near`, `id` and all other words that are not in the reserved
  list may name a collection. A field called `select` works too.
- **Files.** `damage` and `tear` see the log as it is on the disk, so each record is
  written out before them. `tear` on a missing log is `io`.
- **Compaction.** A collection without live points keeps its indexes, all empty, and its
  quantizer gets the scale 1. The HNSW generator starts from its seed again.
- **Snapshots.** The bits of a dead slot in every column are 0.
- **Explain.** It reports every error that the search would, and searches nothing.

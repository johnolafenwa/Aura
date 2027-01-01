# Feature Store Specification

A feature store for machine learning. Teams describe features in a small
language: which events they come from, which windows they add up, and what is
computed from them. The store ingests events, computes the features at every
point in time where they change, builds training sets that never see the future,
and serves the newest values online. This file is the only source for each
version. Two versions that follow it print the same bytes and write the same
files.

All integers in files are little-endian. All code here is written for the suite.
It copies no other project. "The largest" and "ascending" for texts mean the
order of their UTF-8 bytes. `//` rounds down and `%` goes with it.

## 1. Command Line

```text
feature_store <events> <dir>            the benchmark of section 15, then its result line
feature_store script <file> <dir>       run a script (section 12)
```

`<dir>` exists. The store is the directory `<dir>/store`, and is made when it is
missing. All other file names in scripts are relative to `<dir>`. The exit
status is 0, also when commands of a script fail. Any other command line, a size
that is not a whole number from 1 to 100000000, and a script file that cannot be
read print a line `error: ...` with any text, and the status is 1.

## 2. Values

| Type | Code | Values | Text form |
| --- | --- | --- | --- |
| `int` | 1 | whole numbers | `-12` |
| `dec` | 2 | counts of ten-thousandths | `-0.0500`, always four digits after the point |
| `real` | 3 | counts of millionths | `0.333333`, always six digits after the point |
| `bool` | 4 | 0 and 1 | `true`, `false` |
| `str` | 5 | UTF-8 | its bytes |
| `time` | 6 | seconds since 1970-01-01T00:00:00 | `2024-02-29T13:05:00` |

Any value may be null. A null has the empty text form. Except for `str` a value
is kept as a signed 64-bit integer of at most `LIMIT` = 10^18 in size.

**Input.** An `int` is an optional `-` and digits. A `dec` is an optional `-`,
digits, and an optional point with one to four digits. Leading zeros are
allowed. Both are at most 10^12 in size, counted in the units of the type (so
100000000.0000 is the largest `dec`). A `bool` is `true` or `false`. A `time` is
exactly `YYYY-MM-DDTHH:MM:SS` in the Gregorian calendar with a year from 1970 to
2099, hours to 23, minutes and seconds to 59. There is no `real` input.

**Rounding.** Results of floating-point work are rounded at once, so versions in
different languages agree. `real_of(z)` for a 64-bit float `z` is null when `z`
is not a number or `|z| >= 1e12`, and else the integer `floor(z * 1e6 + 0.5)`.
`float_of(n)` for a `real` is `(n as float) / 1e6`. Integers become floats by
rounding to nearest, ties to even.

**Conversion.** An `int` `n` as `real` is `n * 1000000`, and null when `|n| >
10^12`. A `dec` `u` as `real` is `u * 100`, and null when `|u| > 10^16`.

## 3. CSV

A file is UTF-8, or reading it is error `io`. A record is fields separated by
commas and ended by `\n` or `\r\n`; the last may lack its ending. `\r` elsewhere
is an ordinary character. A field that starts with `"` runs to the next single
`"`, and `""` inside it stands for one. A quoted field may hold commas and line
ends. Text between the closing quote and the comma, and an unclosed quote, make
the record bad: after text behind a closing quote the record goes on to the end
of its line (quotes have no meaning there), and an unclosed quote runs to the end
of the file. A `"` in an unquoted field is an ordinary character. An empty line
is skipped.

The first record is the header. It gives the names of the columns, in any order.
A bad header, no header, a name that is there twice, and a name that the reader
needs and does not find are error `header`.

An empty unquoted field is null. An empty quoted field is the empty text for
`str` and does not fit the other types. Otherwise quotes make no difference.

Output has a header, `\n` after each record, and an empty field for null. A
`str` and a header name are quoted when they are empty or hold a comma, a quote,
`\n` or `\r`. A record of one null is an empty line.

## 4. The Definition Language

White space is space, tab, `\r` and `\n`. A comment runs from `#` to the end of
the line. Tokens, each as long as possible:

- **Name.** A letter or `_`, then letters, digits and `_`, all ASCII. The words
  `and or not is null true false` are not names.
- **Number.** Digits, at most 10^12. Digits, a point and one to four digits are a
  `dec`, also at most 10^12 units. A point that no digit follows is a token of its
  own.
- **Duration.** Digits and at once `s`, `m`, `h` or `d`. It is at most 3153600000
  seconds.
- **Time.** `@YYYY-MM-DD` or `@YYYY-MM-DDTHH:MM:SS`, with the limits of section 2.
  `T25:00:00` behind a date is no name but a bad token.
- **Version.** `@` and digits that no `-` follows, from 1 to 1000000.
- **Text.** Between double quotes on one line. `\"`, `\\`, `\n` and `\t` are the
  only escapes.
- **Symbol.** `( ) { } , ; : . = == != < <= > >= + - * /`

A number or duration with a letter, digit or `_` right behind it is an error, and
so are more than four digits after a point and any other character.

```text
file     = { entity | source | view | service }
entity   = "entity" name ":" type ";"                             int or str
source   = "source" name "{" { of | time | key | late | field } "}"
of       = "entity" name "=" name ";"                             the entity's key is in this column
time     = "time" name ";"
key      = "key" name ":" type ";"                                int or str
late     = "late" duration ";"
field    = "field" name ":" type [ "required" ] ";"               int, dec, bool or str
view     = "view" name "version" number "{" { property | feature | derive } "}"
property = "from" name ";" | "by" name ";" | "every" duration ";" | "ttl" duration ";"
         | "delay" duration ";" | "partition" duration ";" | "where" expr ";"
feature  = "feature" name "=" name "(" [ name [ "," number ] ] ")" "over" duration [ default ] ";"
derive   = "derive" name "=" expr [ default ] ";"
default  = "default" [ "-" ] literal
service  = "service" name "{" { use | derive } "}"
use      = "use" name [ version ] [ "(" name { "," name } ")" ] ";"
expr     = all { "or" all }
all      = negated { "and" negated }
negated  = "not" negated | test
test     = sum [ ( "==" | "!=" | "<" | "<=" | ">" | ">=" ) sum | "is" [ "not" ] "null" ]
sum      = product { ( "+" | "-" ) product }
product  = signed { ( "*" | "/" ) signed }
signed   = "-" signed | operand
operand  = literal | name [ "." name ] | name "(" [ expr { "," expr } ] ")" | "(" expr ")"
literal  = number | dec | text | time | "true" | "false"
```

`number` in the rules is a whole one. A type that the note on its rule does not
allow, and any other word there, is a syntax error. A minus in a `default` stands
only before a number. The items of a body come in any order. `time`, `key`,
`late` and each `property` stand at most once. A source needs `time` and at least
one `entity`, a view `from`, `by`, `every` and `ttl`. A version of a view is from
1 to 1000000. `late` and `delay` are `0s` when absent and `partition` is `1d`.

Errors in the text are `syntax: line <n>`, with the line of the first bad token,
counted from 1. All tokens are read first, so a bad token anywhere comes before
bad grammar. A token that starts and has no end is reported on its first line. A
property that stands twice is reported on the line of its second first word, one
that is absent on the line of the closing `}`, and the end of the file on the line
after the last `\n`. A type or number that is not allowed is reported on its own
line.

**Canonical text.** Each definition has one, on one line. It is what the store
keeps and compares:

```text
entity user: int;
source orders { entity user = user_id; time at; key order: int; late 2h; field amount: dec required; }
view spend version 2 { from orders; by user; every 1d; ttl 7d; delay 0s; partition 1d; where (amount > 0); feature total = sum(amount) over 7d default 0; derive half = (total / 2); }
service shop { use spend@2; use other@1 (a, b); derive x = (spend.half + 1); }
```

Entities come first, then `time`, `key` when there is one, `late`, and the fields.
A view has its properties in this order, `where` only when there is one, and then
its features and derived values in the order of the file. A service has all `use`
items first, each with its version. Two-sided operators are `(a + b)`, others
`(-a)`, `(not a)`, `(a is null)`, and `a is not null` is `(not (a is null))`. A
call is `f(a, b)`. A `dec` has four digits after the point, a time is
`@2024-01-01T00:00:00`, a text is written with its escapes. A duration uses the
largest of `d`, `h`, `m`, `s` that divides it, and zero is `0s`. A default is
`default -5`.

## 5. Checks of Definitions

`apply` reads a file of definitions and checks them in their order against the
registry and those before them in the file. The first error is reported as
`<code>: <kind> <name>`, for example `type: view spend`, and then nothing of the
file is kept. The checks of a definition run in the order given here.

**entity.** One with this name and another text is `immutable`.

**source.** In turn for each entity: not in the registry is `unknown`, a second
time is `duplicate`. Two uses of one column name among entities, `time`, `key` and
fields, or a column called `late`, are `duplicate`. A source with this name and
another text is `immutable`.

The **fields** of a source, for its views, are its entities' columns, its key and what
it names with `field`.

**view.**
1. The source is `unknown`. The entity of `by` is `unknown` when the source does
   not have it.
2. `every`, `ttl` or `partition` is 0, or `partition` is not a multiple of
   `every`: `window`.
3. `where` has an error of section 6, or is not `bool`, which is `type`. It sees
   the source's fields and its `time` column.
4. For each feature and derived value in turn: a name that is taken, the name of
   the entity, or `time`, is `duplicate`. For a feature then: the function does not exist: `unknown`; the window is 0 or
   not a multiple of `every`: `window`; the field does not exist: `unknown`; the
   function does not take the arguments: `type`. For a derived value: an
   error of section 6. It sees the features and derived values before it. For
   both: a default of the wrong type is `type`.
5. No feature is `empty`.
6. The same version with another text, and a version below the newest that does
   not exist, are `version`.

**service.** First each `use` in turn: a view or version that does not exist is
`unknown`, a view a second time `duplicate`; for each name in the list, one that is
not in the view is `unknown`, and one a second time `duplicate`. Without a version
it is the newest one now, and stays that one. No `use` is `empty`. Then each
derived value: a name that is taken by an earlier one is `duplicate`, then the
errors of section 6, then the default. A service may be replaced by one with
another text.

An `int` default fits `int`, `dec` and `real`; a `dec` default fits `dec` and
`real`; `str`, `bool` and `time` fit their own type.

**Functions of features**, over the events in the window. Nulls do not count.

| Function | Field | Result |
| --- | --- | --- |
| `count()` | none | `int`, the number of events |
| `count(f)` | any | `int`, the number of values |
| `distinct(f)` | any | `int`, the number of different values |
| `sum(f)` | `int`, `dec` | the type of `f`; null when it is over `LIMIT` in size |
| `mean(f)` | `int`, `dec` | `real_of((sum as float) / (count as float))`, for `dec` `real_of((sum as float) / ((count * 10000) as float))` |
| `min(f)`, `max(f)` | `int`, `dec` | the type of `f` |
| `percentile(f, p)` | `int`, `dec` | the type of `f`: of the `n` values in ascending order the one at place `(p * n + 99) // 100`, counted from 1. `p` is from 1 to 100 |
| `last(f)` | any | the type of `f`: the value of the newest event, and at the same time that of the one stored later |

`count` and `distinct` of nothing are 0. The others are null.

## 6. Expressions

`int`, `dec` and `real` are the numbers. To **unify** some types: all the same
gives that type, all numbers gives `real`, and anything else is error `type`.
Values are converted to the unified type. The parts of an expression are checked
from left to right, each before the operator that joins them. A name that is not
there is `unknown`, and an unknown function too, before its arguments are looked
at. The wrong number of arguments is `type`, after they were checked. Names
in a service are `<view>.<feature>` for what it uses, or an earlier derived value.
In a view `a.b` is `unknown`.

| Form | Types | Result |
| --- | --- | --- |
| `a + b`, `a - b`, `a * b` | two `int` | `int` |
| | other numbers | `real`; `+` and `-` are exact, `*` is `real_of(float_of(a) * float_of(b))` |
| `a / b` | numbers | both as `real`, then `real_of(float_of(a) / float_of(b))`; null when `b` is 0 |
| `-a` | a number | its type |
| `== !=` | types that unify | `bool` |
| `< <= > >=` | types that unify, not `bool` | `bool` |
| `and`, `or`, `not` | `bool` | `bool` |
| `a is null` | any | `bool` |
| `ln(x)`, `exp(x)`, `sqrt(x)` | a number | as `real`, then `real_of` of the function of `float_of(x)`. `ln` of 0 or less and `sqrt` of less than 0 are null. `exp` is null from `x >= 28` and 0 below `x <= -28` |
| `abs(x)` | a number | its type |
| `round(x)` | a number | as `real` `n`, then the `int` `(n + 500000) // 1000000` |
| `least(a, ...)`, `greatest(a, ...)` | two or more that unify to a number | the unified type |
| `clip(x, low, high)` | three that unify to a number | `least(greatest(x, low), high)` |
| `coalesce(a, ...)` | two or more that unify | the first that is not null |
| `if(c, a)`, `if(c, a, b)` | `bool`, then types that unify | `a` when `c` is true, else `b`, or null without `b` |
| `bucket(x, b, ...)` | a number and one or more bounds, which unify | `int`: how many bounds are at most `x`. A bound is a number, or `-` and a number, and they ascend strictly, else `type` |
| `hour(t)`, `weekday(t)` | `time` | `int`: 0 to 23, and 0 for Monday to 6 |
| `length(s)` | `str` | `int`, its bytes |
| `lower(s)` | `str` | `A` to `Z` as `a` to `z` |
| `contains(s, t)` | `str` | `bool` |

A null operand makes the result null, but for these: `is null` and `coalesce`;
`and` is false when one side is false, `or` is true when one side is true; a null
`c` in `if` counts as false, and only the chosen value matters. A conversion that
gives null (section 2) does the same. An `int` or `real` result above `LIMIT` in size is
null. A value of `least` and `greatest` is null when any argument is.

A derived value that is null becomes its default, and so does a feature.

## 7. Columnar Files

Tables are stored in files `*.col`. A `varint` has seven bits a byte, the low ones
first. `zigzag(n)` is `2n` for `n >= 0` and `-2n - 1` below, as a varint. A `string` is a varint
with its number of bytes, and those.

```text
"FSCOL001"                       8 bytes
chunk data                       group by group, and in a group column by column
footer
footer length                    u32
CRC-32 of the footer             u32
"FSCOLEND"                       8 bytes
```

The footer:

```text
varint columns, then for each: string name, u8 type code
varint groups, then for each:
    varint rows
    for each column: u8 encoding, varint size, u32 CRC-32 of its data, varint nulls,
                     zigzag least, zigzag largest
```

A group has 4096 rows, and the last one 1 to 4096. A table without rows has no
groups. `least` and `largest` are over the values that are not null, and both 0
for `str` and when all are null. CRC-32 is the one of zlib.

The data of a chunk: when `nulls` is not 0, a bit for each row, 1 for a value,
the lowest bit of the first byte first and unused bits 0. Then the `v` values
that are not null, in one of these encodings:

| Code | Name | Data |
| --- | --- | --- |
| 0 | plain | a zigzag for each value |
| 1 | delta | a zigzag for the first value, then for each its difference from the one before |
| 2 | packed | zigzag least, u8 width, then for each value the bits of `value - least` |
| 3 | texts | a string for each value |
| 4 | words | varint number of different values, each as a string in the order of its first use, u8 width, then for each value the bits of its place there |

`width` is the number of bits of the largest packed number, 0 for 0. Packed bits
fill bytes from the lowest bit up, low bits of a number first, and unused bits at
the end are 0. The writer takes the smallest of 0, 1 and 2, and of 3 and 4, and on
a tie the lowest code. A chunk without values has encoding 0 (3 for `str`) and
no data for them.

A reader reports `corrupt` for wrong marks, lengths that do not fit, a wrong
CRC-32, an unknown code, an encoding that does not go with the type, values above
`LIMIT` in size, a varint above 64 bits, unused bits that are not 0, and data left over. Opening a
file checks its marks and footer with the encodings in it, and that all chunks fill the file up to
the footer. A chunk is checked when it is read. A file that cannot be read is `io`.

## 8. The Store

```text
store/journal
store/events/<source>-<n>.col
store/offline/<view>@<version>/<partition>-<n>.col
store/online/<view>@<version>-<n>.col
store/served/<service>-<n>.col
```

`n` is the number of the journal record that brings the file in, with at least six
digits. The journal is the truth. A command writes its new files, then appends one
record, and then removes files that the record made useless.

The journal is `FSJOURN1` and records. A record is a u32 length of the body, a u32
CRC-32 of the body, and the body: a u8 kind and the fields. A **part** is varint
partition, string file name without its directory, varint rows, varint bytes. A
**list** is a varint count and the items.

| Kind | Command | Fields |
| --- | --- | --- |
| 1 | `apply` | list of strings: the canonical texts that are new or changed |
| 2 | `ingest` | string source, string batch, varint rows, varint late, zigzag watermark (-1 for none), string file name (empty when there are no rows), varint bytes |
| 3 | `compute` | string view, varint version, varint boundary, list of parts |
| 4 | `backfill` | string view, varint version, varint first partition, list of parts |
| 5 | `compact` | string view, varint version, list of parts |
| 6 | `materialize` | string view, varint version, varint boundary, string file name, varint rows, varint bytes |
| 7 | `serve` | string service, string file name, varint rows, varint bytes |
| 8 | `checkpoint` | varint number of records so far, then the state |

A record of kind 8 is only the first of a journal, takes no number of its own, and
sets the number of records. This order of the definitions is the order of the registry everywhere. The state in it:

```text
list of strings: the canonical texts of all definitions in force: entities, sources, views, services,
                 each kind in the order in which they first came. Each version of a view is one of
                 its own, and a service that was replaced keeps its place
for each source: list of batches: string batch, varint rows, varint late, string file name, varint bytes;
                 then zigzag watermark
for each view:   zigzag boundary (-1 when nothing is computed), varint epoch, varint absorbed;
                 list of parts, by partition and then as they were added;
                 u8 1 and zigzag boundary, varint epoch, string file name, varint rows, varint bytes
                 when it is online, else u8 0
for each service: list of served files: string file name, varint rows, varint bytes
```

**Opening.** The directories `events`, `offline`, `online` and `served` are made.
A journal that is missing, or shorter than 8 bytes and a part of `FSJOURN1`, is made anew. Another beginning is
`corrupt`. Records are read up to the first that is cut short, has length 0 or
the wrong CRC-32, and the journal is cut there. A record with the right CRC-32
that makes no sense is `corrupt`. Then every file below `store` that the journal
does not name is removed. When opening fails, every command until a `reopen` that
works is error `corrupt` or `io`, whichever it was.

## 9. Ingestion

`ingest <source> "<file>"` stores a batch of events. Its name is the text of the
file name, and a name that the source had before is `duplicate`. The columns that the source
names must be in the header, others are ignored. The records are taken in order:

1. A record that is bad, has the wrong number of fields, has a value that does not
   fit its type, or a null in the time, the key, an entity or a `required` field
   is **rejected**.
2. One whose key was stored before, by any batch or earlier in this one, is a
   **duplicate**. Without a `key` there are no duplicates.
3. One with `time < watermark - late` is **late**. The watermark is the largest
   time of all stored events that are not late, as it was before this batch. The first
   batch has no late events. Late events are stored.

A source holds at most 4000000 events. A batch that would pass that is `full`, and
nothing is stored. The columns of the file are the entities' columns, `time`'s, the key's, the
fields and a `bool` `late`, in this order and under the names in the source.

The **closed time** of a source is `watermark - late`. Every event before it was
seen, or is late.

## 10. Computing Views

A view has a row for an entity at each **boundary**, a multiple of `every`, where
its features may change. A row at boundary `T` describes the events with
`T - window <= time < T`, for each feature with its window. So it holds nothing from `T` on.

`compute <view> to @time` or `compute <view> to closed` moves the view's
boundary `M` up to `B`. `B` is the time, or the closed time, rounded down to a
multiple of `every`. A source without a watermark, a `B` below 0, and a `B` after
the closed time are `open`. When `B <= M` nothing happens and all counts are 0.

The events that count are those for which `where` is true, and which are not late
or are in one of the first `absorbed` batches of the source (0 until a backfill). An
entity gets a row at each boundary `T` with `M < T <= B` where an event enters a window
or leaves one: one with `T - every <= time < T`, or
`T - w - every <= time < T - w` for the window `w` of some feature. Before the first `compute` there
is no `M` and `T` starts with the first events.

Rows go to partitions, `T // partition`. Each partition that gets rows gets one
new file. Its columns are the entity (under the entity's name), `time` with `T`,
and the features and derived values. It is sorted by entity, then time.

`backfill <view> from @time` computes again with the late events that came
since. `A` is the time rounded down to a multiple of `every`. Nothing computed is
`empty`, and `A > M` is `open`. `absorbed` becomes the number of batches
that the source has. All rows with `A <= T <= M` are replaced: new ones are computed as above
for `A < T <= M`, and at `A` for every entity that has an event that counts with
`A - w - every <= time < A`, where `w` is the largest window. The partitions from
`A // partition` on get at most one new file each, the first with the old rows
before `A` too. They lose their old files. The view's `epoch`, which starts at 0,
goes up by 1.

`compact <view>` gives each partition with more than one file a single one with
the same rows, sorted as above. When there is none, no record is written.

## 11. Reading Features

**Reading rule.** A row of a view with the boundary `T` can be seen from
`T + delay` on. For an entity and a time `t`, the **row at `t`** is the newest one
that can be seen. None is `missing`. When `t - T > ttl` it is `stale`. Otherwise it is a `hit`.
For `missing` and `stale` each feature and derived value is its default,
or null without one.

**Outputs of a service** are, for each `use` in turn, the chosen names in the order in which
they are listed (or all, in the view's order) as columns `<view>__<name>`, and then its derived values
under their own names.

**Request files.** A CSV file with the column `time` and one for each entity
that the views of the service need, under the entity's name. Other columns are
kept as `str`. A record that is bad, has the wrong number of fields, or whose
time or entity is null or does not fit is `row: <n>`, counted from 1 after the header.

`training <service> "<requests>" to "<name>"` answers each request from the rows on
disk. It writes `<name>.csv` and `<name>.col` with the columns of the request file, then the
outputs. A pair of request and view is `ahead` when the view has no boundary, or
`t >= M + every`: newer rows may be missing.

`materialize <view>` puts the newest row of each entity online. Nothing computed
is `empty`. When the view is online with the same epoch, only rows after its
boundary there are read, and if it has the same `M` nothing happens (`updated` and `expired`
are 0). Otherwise it starts from nothing. Then rows with `M - T > ttl` are
dropped. The new file has the columns of the view, sorted by entity, and the old one is
removed.

`serve <service> "<requests>" to "<file>" batch <n>` answers the requests from the
online rows, `n` at a time, with `n` from 1 to 10000. The reading rule holds for the one row that is
there, and a view that is not online has none. A batch looks up each different key
of a view once. The answers go to `<file>` as CSV like in `training`, and to a file in
`served` with the columns `time` and the outputs. Without requests nothing goes to `served`
and no record is written.

**Drift.** `drift <service> "<name>"` compares `<name>.col` with all that the
service served. Files in `served` whose columns are not the present outputs with
their types are left out. No served row is `empty`. An output that `<name>.col`
lacks is `unknown` and one of another type `type`. For each output in turn:

- `n` and `m` are the numbers of values, not null, in training and in serving,
  `null` shares are `real_of(nulls / rows)`, or 0 without rows.
- For numbers, `mean` is `real_of` of the float mean: the exact sum of the integers, as a
  float, over `n`, and that over 1, 10000 or 1e6 for `int`, `dec` and `real`.
- Bins for numbers: the edges are the different ones among the training values, in ascending order, at the
  places `(i * n + 9) // 10` for `i` from 1 to 9, counted from 1. The bin of `x` is the number of
  edges below `x`. There is one bin more than edges.
- Bins for `str`, `bool`: one for each of the 20 most frequent training values (ties: the
  smaller value first), in that order, and one for all others.
- With `k` bins, `p = (count in training + 0.5) / (n + 0.5 * k)` and `q` the same for serving with `m`.
  `psi` is `real_of` of the sum of `(q - p) * ln(q / p)` over the bins from the first, computed in 64-bit floats as written.
- `ks` for numbers is the largest difference between the two shares of values
  at most `x`, over all `x`: `real_of(D / (n * m))`, where `D` is the largest `|a * m - b * n|` with
  `a` and `b` the counts, both numbers as floats.
- `status` is `ok` when `psi < 0.1`, `warn` when `psi < 0.25` and `drift` from there on. If `n` or `m` is 0
  it is `empty`, and `psi` and `ks` are `-`. A mean without values, and `mean` and `ks` of other
  types than numbers, are `-`.

## 12. Scripts

A script has one command a line. Lines are cut at `\n`. White space (space, tab, `\r`) at both
ends is dropped, and a line that is empty or starts with `#` is skipped. For any other
the program prints `> ` and the line, runs it, and prints what it gives. An error prints
`error: ` and its text. The tokens are those of section 4, also the comments. A bad token is `syntax`
(without a line), and a command that does not exist or does not have the
form given here is `usage`. A `<view>` is a name with an optional version, and
without one the newest. A `<key>` is a number (with an optional `-`) or a text.

| Command | Output |
| --- | --- |
| `apply "<file>"` | for each definition `<kind> <name> <new, changed or unchanged>`; a view is `view spend@2` |
| `ingest <source> "<file>"` | `rows=<records> stored=<n> rejected=<n> duplicate=<n> late=<n> watermark=<time or ->` |
| `compute <view> to <time or closed>` | `rows=<n> entities=<n> files=<n> from=<M before, or -> to=<M after>` |
| `backfill <view> from <time>` | `rows=<new> replaced=<old rows with T >= A> files=<n> from=<A> to=<M>` |
| `compact <view>` | `merged=<old files> files=<new files> rows=<rows in them>` |
| `materialize <view>` | `rows=<online rows> updated=<rows read> expired=<dropped>` |
| `training <service> "<file>" to "<name>"` | `rows=<n> hits=<n> stale=<n> missing=<n> ahead=<n> bytes=<size of .col>` |
| `serve <service> "<file>" to "<file>" batch <n>` | `requests=<n> batches=<n> lookups=<n> hits=<n> stale=<n> missing=<n>` |
| `drift <service> "<name>"` | for each output `<column> train=<n> served=<m> null_train=<real> null_served=<real> mean_train=<real or -> mean_served=<real or -> psi=<real or -> ks=<real or -> status=<word>` |
| `show <view> <key>` | the entity's offline rows by time, as CSV with a header |
| `online <view> <key>` | its online row as CSV with a header, or `absent` |
| `lineage <a>.<b>`, `lineage <view><version>.<b>` | section 13 |
| `describe <kind> <name>` | the canonical text; for `view` a `<view>` |
| `list` | section 13 |
| `checkpoint` | `bytes=<size of the new journal>` |
| `reopen` | `records=<n> dropped=<bytes cut off> removed=<files removed>` |
| `check` | `files=<n> bytes=<n> damaged=<n>`, then `damaged <path>` for each |
| `files` | for each file in the store `<path> <bytes> <CRC-32 as 8 hex digits>`, by path, paths relative to `store` |
| `print "<file>"` | the file; when it does not end in `\n`, one is added |
| `cut "<file>" <n>` | `bytes=<new size>`: drops the last `n` bytes, or all when there are fewer |
| `flip "<file>" <n>` | `flipped`: inverts all bits of byte `n`, counted from 0; past the end is `usage` |

A key of the wrong type in `show` and `online` is `type`. A `<view>`, source, service or name
that does not exist is `unknown`. The path in `print`, `cut` and `flip` is
relative to `<dir>`. Only `print`, `cut`, `flip`, `files` and `reopen` work when the
store is not open.

**`checkpoint`** writes a journal with one record of kind 8 to `store/journal.tmp` and
renames it. **`reopen`** closes the store and opens it as in section 8; a kind 8
record counts in `records`. **`check`** reads all files that the
journal names, by source and batch, then by view and part, each view's parts before
its online file, then by service. A file is damaged when it cannot be read, has another size, number of rows
or a corrupt part. `files` and `bytes` are as the journal has them.

**Order of errors.** The form of the command, then names of sources, views and services, then
`duplicate` of a batch, then keys, then the state of the view (`empty`, `open`), then reading the file of the
command (`io`, `header`, `row`), then `full`, then other files in the
order in which this text reads them. In `apply`: `io`, `syntax`, the checks. In `drift`: the training file,
`empty`, the outputs in turn.

## 13. Lineage and Lists

`lineage a.b` is about the output `b` of the view `a`, or if there is no such view and no version is given
about the field `b` of the source `a` (or its time). Otherwise it is `unknown`.

For a feature or derived value:

```text
feature spend@2.half real
from feature spend@2.total
from field orders.amount
to feature spend@2.other
to service shop
```

The first line has the type. `from feature` are the features and derived
values it is made of, directly or not, in the view's order. `from field` are the fields that these and
it use, and those in `where`, in the order of the columns in section 9. `to feature` are those of the view that are made of it, directly or not, in the view's
order. `to service` are the services that use this version and take it or
anything made of it as an output, in the order of the registry.

For a field: `field orders.amount dec`, then `to feature` for all views of that source with their
versions, in the order of the registry, and in each for all names that use the field (in `where` it counts for all),
and `to service` for the services that have one of these as an output.

`list` prints, in the order of the registry:

```text
entity user int
source orders batches=2 events=10 late=1 watermark=2024-01-05T00:00:00 closed=2024-01-04T23:00:00
view spend@2 boundary=2024-01-04T00:00:00 epoch=0 files=3 rows=20 online=5
service shop outputs=4 served=100
```

A time that is not there or is below 0 is `-`, and so is `online` when the view is not online.

## 14. Rules For Each Version

- **Ordinary Rust** is what a competent Rust programmer writes from this file with the standard library and
  common crates. It uses the same methods as the Aura version: columns as vectors with a vector of flags for the nulls,
  expressions a column at a time, events sorted by entity and time, rows as ranges
  of events with a running aggregate that adds at one end and drops at the other
  (a sorted vector for percentiles, a queue of candidates for `min` and `max`, counters for `distinct`),
  binary search for the training join, a hash map from key to row online, and a CRC-32 with one table.
- **Expert Rust** may change every data structure, algorithm and dependency,
  use `unsafe` and SIMD, and use one thread. It keeps the files, the language and the output.
- **Aura** follows the same file in ordinary Aura with contracts.
- Every version runs on one thread.
- No dataframe library, query engine, feature store or columnar file library may be linked.

## 15. Benchmark

`rng()` is `state = state * 48271 % 2147483647`, starting from 97, and gives the new state. `n` is the
size, `orders = (n + 1) // 2`, `visits = n // 2`, `users = n // 100 + 10`, `items = n // 1000 + 20`,
`START` = 2024-01-01T00:00:00 and `SPAN` = 5184000 seconds. `item(x)` is `item-` and `x` with at least four digits.
Lists:

```text
channels = [web, app, web, store, app, web, partner, test]
coupons  = [SAVE5, "SPRING, 20%", FRIEND, "BUY ""2"""]          as they stand in the file, with quotes
devices  = [phone, laptop, tablet]
```

1. Write the files, in this order, with one generator. A column list gives the header.

   `orders-<b>.csv` for `b` from 0 to 7: `order_id,user_id,item,amount,quantity,channel,coupon,at`. Order `i` from
   1 to `orders` is in file `(i - 1) * 8 // orders`. With `r = rng()`, `s = rng()`:
   - order_id: `i`, but `i - 1` when `i % 97 == 0`
   - user_id: `(r % users) * (s // 3 % users) // users + 1`
   - item: `item((s // 11 % items) * (r // 5 % items) // items)`
   - amount: `<s // 13 % 300 + 1>.<r // 17 % 100, two digits>`, but `n/a` when `i % 499 == 0`
   - quantity: `r // 19 % 5 + 1`
   - channel: `channels[s // 23 % 8]`
   - coupon: empty when `s % 4 != 0`, else `coupons[s // 29 % 4]`
   - at: `START + i * SPAN // (orders + 1) - r // 7 % 1800`, and when `s % 50 == 0` minus `s // 50 % 259200` more

   `visits-<b>.csv` in the same way: `visit,user_id,item,seconds,device,clicked,at`. Visit `i` from 1 to `visits`,
   `r = rng()`, `s = rng()`:
   - visit: `v` and with eight digits `i`, but `i - 1` when `i % 89 == 0`
   - user_id and item: as for orders
   - seconds: `r // 19 % 600`, but empty when `s % 9 == 0`
   - device: `devices[s // 23 % 3]`
   - clicked: `true` when `r % 3 == 0`, else `false`
   - at: `START + i * SPAN // (visits + 1) - r // 7 % 1800`, and when `s % 40 == 0` minus `s // 50 % 259200` more

   `requests-<b>.csv` for `b` from 0 to 7: `user,item,time`, with `n // 40 + 1` rows, `k` from 0, `r = rng()`, `s = rng()`:
   user `r % (users + users // 20 + 1) + 1`, item `item(s % items)`, time `START + (b + 1) * SPAN // 8 + k`.

   `labels.csv`: `request,user,item,time,label`, with `n // 10 + 1` rows, `k` from 1, `r = rng()`, `s = rng()`:
   request `k`, user `(r % users) * (s // 3 % users) // users + 1`, item `item(r // 5 % items)`, time
   `START + s % SPAN`, label `r // 7 % 2`.

   `first.features` and `second.features`:

   ```text
   entity user: int;
   entity item: str;

   source orders {
       entity user = user_id;
       entity item = item;
       time at;
       key order_id: int;
       late 1h;
       field amount: dec required;
       field quantity: int required;
       field channel: str;
       field coupon: str;
   }

   source visits {
       entity user = user_id;
       entity item = item;
       time at;
       key visit: str;
       late 1h;
       field seconds: int;
       field device: str;
       field clicked: bool;
   }

   # What a customer spends. One row a day at most.
   view user_spend version 1 {
       from orders;
       by user;
       every 1d;
       ttl 14d;
       delay 1h;
       partition 10d;
       where channel != "test";
       feature spent_7d = sum(amount) over 7d default 0;
       feature spent_30d = sum(amount) over 30d default 0;
       feature orders_7d = count() over 7d;
       feature mean_30d = mean(amount) over 30d;
       derive trend = spent_7d / (spent_30d / 4.0) default 0;
   }

   view user_activity version 1 {
       from visits;
       by user;
       every 6h;
       ttl 7d;
       partition 5d;
       feature visits_1d = count() over 1d;
       feature visits_7d = count() over 7d;
       feature seconds_7d = sum(seconds) over 7d default 0;
       feature typical = percentile(seconds, 50) over 7d;
       feature items_7d = distinct(item) over 7d;
       feature device = last(device) over 7d default "none";
       derive busy = ln(1 + seconds_7d) / ln(2);
   }

   view item_stats version 1 {
       from orders;
       by item;
       every 6h;
       ttl 30d;
       partition 10d;
       where channel != "test" and quantity > 0;
       feature sold_7d = sum(quantity) over 7d default 0;
       feature buyers_7d = count(quantity) over 7d;
       feature low = min(amount) over 7d;
       feature high = max(amount) over 7d;
       feature p90 = percentile(amount, 90) over 7d;
       derive spread = (high - low) / high default 0.0;
   }

   service checkout {
       use user_spend (spent_7d, trend, mean_30d);
       use user_activity;
       use item_stats;
       derive loyal = user_spend.spent_7d > 100.0 and user_activity.visits_7d >= 3;
       derive price_level = bucket(item_stats.p90 / coalesce(user_spend.mean_30d, 100.0), 0.5, 1.0, 1.5, 2.0);
   }
   ```

   ```text
   # A second version of the spending view, with more windows.
   view user_spend version 2 {
       from orders;
       by user;
       every 1d;
       ttl 14d;
       delay 1h;
       partition 10d;
       where channel != "test" and amount >= 2.0;
       feature spent_1d = sum(amount) over 1d default 0;
       feature spent_7d = sum(amount) over 7d default 0;
       feature spent_30d = sum(amount) over 30d default 0;
       feature mean_30d = mean(amount) over 30d;
       feature biggest = max(amount) over 30d;
       feature p90 = percentile(amount, 90) over 30d;
       feature items_30d = distinct(item) over 30d;
       feature coupon = last(coupon) over 30d default "";
       derive trend = spent_7d / (spent_30d / 4.0) default 0;
       derive level = round(sqrt(spent_30d)) + if(coupon == "", 0, 1);
   }

   service checkout {
       use user_spend (spent_1d, spent_7d, trend, mean_30d, level, coupon);
       use user_activity;
       use item_stats;
       derive loyal = user_spend.spent_7d > 100.0 and user_activity.visits_7d >= 3;
       derive price_level = bucket(item_stats.p90 / coalesce(user_spend.mean_30d, 100.0), 0.5, 1.0, 1.5, 2.0);
   }

   service ranking {
       use item_stats;
       derive hot = clip(ln(1 + item_stats.sold_7d), 0.0, 8.0);
   }
   ```

   (Indented here by three spaces. Each line ends in `\n`.)
2. Open the store in `<dir>/store`, which must not be there before (it is removed when it is), and run this script. The lines from `ingest` to
   `serve` stand there for each `b` from 0 to 7, and the line with `second.features` only for `b = 4`.

   ```text
   apply "first.features"
   ingest orders "orders-<b>.csv"
   ingest visits "visits-<b>.csv"
   apply "second.features"
   compute user_spend to closed
   compute user_activity to closed
   compute item_stats to closed
   materialize user_spend
   materialize user_activity
   materialize item_stats
   serve checkout "requests-<b>.csv" to "answers-<b>.csv" batch 200
   backfill user_spend@1 from @2024-01-15
   backfill user_activity from @2024-02-01
   compact item_stats
   training checkout "labels.csv" to "training"
   drift checkout "training"
   checkpoint
   materialize user_activity
   serve checkout "requests-7.csv" to "answers-7.csv" batch 200
   cut "store/journal" 5
   reopen
   serve checkout "requests-7.csv" to "answers-7.csv" batch 200
   show user_spend 3
   online item_stats "item-0002"
   lineage orders.amount
   lineage user_activity.busy
   check
   list
   ```
3. `checksum` is the 64-bit FNV-1a hash of all that the script printed: start from 14695981039346656037, and
   for each byte XOR it in and multiply by 1099511628211, wrapping. `files` is the CRC-32 of these files one
   after another: every file below `store` by its path relative to `store`, ascending, then `training.csv`, `training.col`
   and `answers-0.csv` to `answers-7.csv`. `stored` is the number of stored events of both sources, `offline`
   the number of rows in the parts of all views at the end, and `training` the rows of the training set.
   All print as unsigned decimals.

```text
feature_store events=<n> stored=<n> offline=<n> training=<n> files=<crc> checksum=<hash>
```

## 16. Settled Cases

These follow from the text above or settle what it leaves open. Every version does the same.

- **Opening.** The bytes of a journal with less than 8 bytes count as `dropped`. A new store has `records=0`. A
  record makes no sense when its fields run past its end or leave bytes over, a text in it is not
  one definition, or it names a source, view or service that is not there. A version may repeat
  the checks of section 5 or leave them out.
- **Same key.** A batch counts a record as a duplicate also when the earlier one with its key was late.
- **`compute`** writes a record even when no row is new, as long as `B > M`.
- **`backfill`** writes a record always. A partition that loses all its rows has no parts after it.
- **`materialize`** without rows writes a file with no groups.
- **Removing** a file that is not there is no error.
- **`serve`** counts `hits`, `stale` and `missing` for each pair of request and view.
- **Two uses of an entity.** Views of a service may have different entities. A request file has a column for each.
  An entity called `time` has the column of the request's time.
- **`training`** may name a request column like an output. `drift` takes the last column of a name.
- **Packed numbers.** A `width` above 62 is `corrupt`, and so is a number that leaves `LIMIT` when `least` or a
  difference is added.
- **Damaged files.** A command that needs a value of a damaged chunk is `corrupt`. A version may leave out files, groups and
  columns that cannot change the answer, so whether a command finds damage there is not settled, and no
  test depends on it. The keys that a source has stored are read from its files when they are first needed, which is
  at a batch after the store was opened. Only `check` reads everything.
- **`print`** of an empty file prints an empty line. A file that is not UTF-8 is `io`.

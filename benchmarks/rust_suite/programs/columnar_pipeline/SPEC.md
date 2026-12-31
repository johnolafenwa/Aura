# Columnar Pipeline Specification

A data pipeline tool: it reads CSV files into typed columns, stores them in a
compressed columnar file, and runs queries written in a small pipeline
language. This file is the only source for each version. Two versions that
follow it print the same bytes and write the same files.

All integers in files are little-endian. All code here is written for the
suite. It copies no other project.

## 1. Command Line

```text
columnar_pipeline <rows> <dir>            the benchmark of section 9, then its result line
columnar_pipeline script <file> <dir>     run a script (section 8)
```

`<dir>` exists. File names in scripts are relative to it.

## 2. Types

| Type | Values | Text form |
| --- | --- | --- |
| `int` | signed 64-bit | `-12` |
| `dec` | signed 64-bit count of hundredths | `-0.05`, always two digits after the point |
| `date` | days since 1970-01-01, years 0001 to 9999, Gregorian | `2024-02-29` |
| `bool` | | `true`, `false` |
| `str` | UTF-8 | its bytes |
| `float` | 64-bit binary | six digits after the point, rounded to nearest, ties to even on the exact value |

Every column has one type, and any value may be null. `float` exists only in
results: it cannot be in a CSV schema or be written with `write`, which is
error `type`. A `float` that is not finite is error `overflow`.

## 3. CSV

Input is UTF-8, or the read is error `io`. A record is fields separated by
commas and ended by `\n` or `\r\n`; the last may lack its ending. A field that
starts with `"` runs to the next single `"`, and `""` inside it stands for
one. A quoted field may hold commas and newlines. Text between the closing
quote and the comma, and an unclosed quote, make the record bad. A `"` in an
unquoted field is an ordinary character. A line that is empty is skipped.

The first record is the header and is not read as data. Fields match the
schema by position. An empty unquoted field is null. An empty quoted field is
the empty text for `str` and bad for the other types. `int` is an optional `-`
and digits. `dec` is an optional `-`, digits, and an optional point with one
or two digits. `date` is exactly `YYYY-MM-DD` and must exist. `bool` is `true`
or `false`. There are no spaces around values.

A record is rejected when it is bad, has the wrong number of fields, has a
field that does not fit its type or range, or a null in a `required` column.
Rejected records are counted and skipped.

Output has a header of column names, `\n` endings, and an empty field for
null. A `str` is quoted when it is empty or holds a comma, a quote, `\n` or
`\r`.

## 4. Columnar Files

A file is the 8 bytes `ACOLFMT1`, the column chunks, the footer, the footer's
length (4), the CRC-32 of the footer (4), and the 8 bytes `ACOLEND1`. CRC-32
is the common one: reflected polynomial `EDB88320`, initial value and final
XOR all ones.

Rows are cut into groups of `group` rows, 65,536 unless `write` says
otherwise; the last may be shorter. A table without rows has no groups. For
each group in order, one chunk per column in order.

A **varint** has seven bits a byte, low bits first, the high bit set on all
but the last. **Zigzag** maps `v` to `(v << 1) ^ (v >> 63)`. **Bit packing**
with width `w` puts each value's `w` low bits after those before it, starting
at the lowest bit of the first byte, and pads the last byte with zeros. A
width of 0 takes no bytes. The width of a set of unsigned 64-bit values is the
number of bits of the largest, so 0 when all are 0.

### Chunk Body

If the chunk has nulls, a bitmap of `ceil(rows / 8)` bytes comes first, with
the bit set, lowest bit first, for a row that has a value. Then come the
encoded values of the rows that have one. `v` is the number of those. With
`v = 0` nothing follows and the encoding is 0.

| Code | For | Layout |
| ---: | --- | --- |
| 0 plain | `int`, `dec`, `date` | 8 bytes a value |
| 1 runs | the same | for each run of equal values: its length as a varint, the value as a zigzag varint |
| 2 packed | the same | the smallest value (8), width (1), then each value minus the smallest, packed |
| 3 deltas | the same | the first value (8), the smallest difference (8), width (1), then each difference from the value before minus the smallest, packed. The differences are signed and wrap to 64 bits. It needs `v >= 2`. |
| 4 bits | `bool` | one bit a value |
| 5 dictionary | `str` | the number of distinct values (4), each as a varint byte length and bytes in order of first appearance, then the position of each value, packed with the width of the largest position |
| 6 text | `str` | a varint byte length and bytes for each value |

Subtractions of the smallest are done in 64-bit wrapping arithmetic and are
unsigned. An integer chunk uses the encoding with the fewest bytes, and the
lowest code on a tie. A text chunk uses code 5 when it is smaller than code 6.

### Compression

The body is then compressed. The compressed form is stored if its length is at
most seven eighths of the body's, compared as `8 * compressed <= 7 * body`.
Otherwise the body is stored as it is.

The form is a list of steps. A step is a varint literal count, that many
bytes, a varint `m`, and if `m > 0` a 2-byte distance `d`: copy `m + 3` bytes
from `d` bytes back, one at a time, so they may overlap. `m = 0` ends the
list.

The compressor is fixed, so that files are equal. It keeps a table of 4,096
positions, empty at first. At position `i`, starting from 0, while
`i + 4 <= length`:

1. `h` is the 4 bytes at `i` as an unsigned 32-bit number, times 2654435761
   modulo 2^32, shifted right by 20.
2. `c` is the table's entry for `h`, which is then set to `i`.
3. If `c` is set, `i - c <= 65535` and the 4 bytes at `c` and `i` are equal,
   extend the match forward as far as the bytes agree within the body. Write a
   step with the literals since the last match, and go on after the match.
   Positions inside a match do not enter the table.
4. Otherwise `i` goes up by one.

At the end, write a step with the remaining literals and `m = 0`.

### Footer

| Size | Field |
| --- | --- |
| 2 | number of columns |
| | for each: name as varint length and bytes, type (1): 1 `int`, 2 `dec`, 3 `date`, 4 `bool`, 5 `str` |
| 4 | number of groups |
| | for each: rows (4), then for each column a chunk entry |

A chunk entry is: offset in the file (8), stored length (4), body length (4),
encoding (1), compressed 0 or 1 (1), null count (4), CRC-32 of the stored
bytes (4). Then, for `int`, `dec` and `date` chunks with `v > 0`, the smallest
and largest value (8 each); for `str` chunks with `v > 0`, the first 16 bytes
of the smallest and of the largest value, each as a varint length and bytes,
and then 1 if the largest was cut, else 0. Text compares by bytes.

A reader checks the magic bytes, the lengths, the CRC of the footer when it
opens a file, and the CRC of each chunk when it reads it. A failure is error
`corrupt`.

## 5. The Language

A script is statements, each ended by `;`. Spaces and newlines separate
tokens. `#` starts a comment to the end of the line. Keywords and names are
case-sensitive. A name is an ASCII letter or `_`, then letters, digits and
`_`. Any name that is not one of these words may be a column or a table: `and
or not in between is null true false as`. Text is in double quotes with the
escapes `\"`, `\\`, `\n` and `\t`. It cannot hold a line break: an unclosed text ends with its
line and is error `syntax`. `int` literals are digits, `dec` literals
have a point with one or two digits, and a date literal is `@2024-02-29`. A
number out of range is error `overflow`, and a date that does not exist is
error `syntax`.

```text
read "file" (name type [required], ...) as table ;     prints rows=<n> rejected=<n>
write table to "file" [group <int>] ;                  prints bytes=<n> groups=<n>
open "file" as table ;                                 prints rows=<n>
let table = pipeline ;                                 prints rows=<n>
show pipeline ;                                        prints the rows as CSV output
save pipeline to "file" ;                              writes CSV output, prints rows=<n>
stats table ;                                          see section 7
counters ;                                             see section 7

pipeline: from table [| stage]...
stage:
  where expr
  select expr [as name], ...
  derive name = expr, ...
  join [left|semi|anti] table on name == name [, name == name]...
  group name, ... agg name = aggregate, ...
  agg name = aggregate, ...
  sort name [desc], ...
  limit <int> [offset <int>]
  distinct [name, ...]
  window [by name, ...] [order name [desc], ...] derive name = window_function, ...
  union table
```

A table name can be defined again. A pipeline reads the tables as they are at
that time.

**Expressions**, loosest first: `or`; `and`; `not`; one of `== != < <= > >=`,
`[not] in (literal, ...)`, `[not] between a and b`, `is [not] null`, which do
not chain; `+ -`; `* / %`; unary `-`; and a literal, `null`, a name,
`f(...)` or `(expr)`. A literal in `in` may have a `-` in front.

**Typing.** Each expression has one type, found before any row is read.

- `int`, `dec` and `float` mix in arithmetic and comparisons. With a `float`
  the other is converted to `float`, a `dec` as its count divided by 100.0.
  Otherwise with a `dec` the `int` is multiplied by 100.
- `+ - *` give the common type. `dec * dec` is the product of the counts
  divided by 100, rounded half away from zero.
- `/` always gives `float`, of both sides converted. Division by zero is null.
- `%` takes two `int`s, has the sign of the left, and is null for a zero.
- `date + int`, `date - int` give a date; `date - date` gives an `int`.
- `str + str` joins.
- Other types compare only with their own type. `false < true`. Text compares
  by bytes.
- `null` takes the type the context needs. Where the context gives none, as
  in `select null as x`, it is error `type`.
- 64-bit overflow, or a date outside the years 0001 to 9999, is error
  `overflow`.

**Nulls.** An operator with a null operand gives null, except that `and`, `or`
and `not` use three-valued logic. `x in (...)` is null for a null `x`; the
list cannot hold `null`. `where` keeps rows that are true. Rows that an `if`
or a `coalesce` does not use, and the right side of `and` and `or` where the
left decides, never raise an error.

| Function | Result |
| --- | --- |
| `year(d)`, `month(d)`, `day(d)` | `int` |
| `weekday(d)` | `int`, 0 for Monday |
| `month_start(d)` | the first of that month |
| `length(s)` | characters (Unicode scalars) |
| `lower(s)`, `upper(s)` | ASCII case change |
| `substr(s, start, count)` | characters from `start`, counted from 0; a range outside the text is cut to it, and negative numbers are 0 |
| `contains(s, t)`, `starts_with(s, t)`, `ends_with(s, t)` | `bool` |
| `replace(s, a, b)` | every `a` replaced, left to right; `s` if `a` is empty |
| `text(x)` | the text form of any value |
| `int(x)` | a `dec` or `float` cut toward zero, an `int` as it is |
| `dec(x)` | an `int` or `dec` |
| `float(x)` | an `int`, `dec` or `float` |
| `abs(x)` | a number |
| `sqrt(x)` | `float`; null for a negative number |
| `least(a, b)`, `greatest(a, b)` | of one common type; null if either is |
| `coalesce(a, b, ...)` | the first that is not null, of one common type, at least two |
| `if(c, a, b)` | `a` when `c` is true, else `b`, of one common type |

A common type is the type itself when all are equal, and the arithmetic
common type for numbers. A wrong number of arguments or a wrong type is error
`type`. An unknown function is error `no such function`.

**Aggregates**: `count()` counts rows, `count(e)` values, `distinct(e)`
different values, `sum(e)` of numbers in the type of `e`, `avg(e)` of numbers
as `float`, `min(e)`, `max(e)` of any type but `bool`, `first(e)` and
`last(e)` the first and last value that is not null. They skip nulls. Without
values the counts are 0 and the others null. `sum` of `float` adds in row
order starting from 0.0. `avg` is the exact sum converted as `float(x)` does,
divided by the count as a `float`; of `float` values it is their `sum` divided
by the count. An aggregate or window function anywhere but in its place is
error `no such function`.

**Window functions**: `row_number()` from 1; `rank()`, one more than the
number of rows before the first row with an equal order key; `running_sum(e)`
up to this row, skipping nulls, null before the first value; `lag(e, n)` and
`lead(e, n)`, the value `n` rows before or after in the partition or null,
with `n` an `int` literal of at least 0; `total(e)`, the `sum` over the
partition.

## 6. Stages

- **where**, **derive** and **select** keep the row order. `derive` adds
  columns at the end from left to right, and each may use those before it. If
  the name exists, the column is replaced in its place, with its new type. A `select` item
  without `as` must be a name.
- **join** matches the left columns named first with the right columns named
  second, `NULL` keys never. Key types must be equal. The result is each left
  row in order, with its matches in the right table's order. The columns are
  the left ones, then the right ones except its key columns; a right name that
  is already there gets `_right` added. `left` keeps left rows without a match
  and fills nulls. `semi` keeps left rows with a match, once, `anti` those
  without, and both add no columns.
- **group** gives a row for each different combination of keys, where null
  equals null, in order of first appearance: the keys, then the aggregates.
- **agg** gives one row.
- **sort** is stable. Nulls come first, and last with `desc`. `false` before
  `true`. `float` compares as numbers.
- **limit** skips `offset` rows, then keeps that many.
- **distinct** keeps the first row for each combination of the named columns,
  or of all columns. All columns stay.
- **window** splits the rows by the `by` columns, null equal to null, and
  orders each partition stably. It adds the new columns, as `derive` does, but
  each function sees only the columns before the stage. The rows keep their
  order.
- **union** adds the rows of a table with the same column names and types in
  the same order, or it is error `type`.

Two columns with one name in a schema, `select`, `group` or `agg` are error
`duplicate`. So is a `_right` name that exists.

## 7. Reading From Files, Stats And Counters

`open` reads only the footer. Chunks are read and checked when a pipeline
needs them, each time. A chunk that is needed is read once per pipeline.

**Skipped groups.** The `where` stages directly after `from` are split at
their top-level `and`s. A part `name op literal` or `literal op name`, with
`op` one of `== < <= > >=`, `name between literal and literal`, or
`name in (...)`, on an `int`, `dec`, `date` or `str` column with literals of
exactly that type, rules a group out when the smallest and largest value show
that no row can match. A group where the column has only nulls is ruled out
too. For a `str`, a largest value that was cut stands for any text that
starts with it, so it never rules out a text that starts with it or is less
than it. A literal here may have a `-` in front.

**Read columns.** Walk the stages after `from`. Every source column that a
stage names is needed, wherever the name appears in it. The walk ends after
the first `select`, `group` or `agg`. A `distinct` without names, a `union`,
or the end of the stages makes every column needed.

`counters` prints, since the program started:
`groups_read=<n> groups_skipped=<n> chunks_read=<n>`. Only pipelines from an
opened table count. A chunk of a skipped group is not read. `write` and
`stats` of an opened table read no chunks that count, and a `join` or `union`
with an opened table reads all of its columns and groups, which count.

`stats table` prints for each column, in order:

- an opened table: `<name> <type> nulls=<n> stored=<bytes> raw=<bytes>
  encodings=<list>`, on one line, where the list is the encoding codes of its
  chunks, each once, in ascending order, joined by commas, and `-` when there
  are none
- another table: `<name> <type> nulls=<n>`

**Errors.** An error prints `error: <code>` in place of the statement's
output, and the script goes on. A statement that fails defines no table and
leaves no output file. Codes: `syntax`, `no such table`, `no such column`,
`no such function`, `duplicate`, `type`, `overflow`, `corrupt`, `io`. A script
that cannot be split into tokens and statements prints one `error: syntax`
for the statement, and continues after the next `;` outside a text.
Everything about names and types is checked before any row is read. When a
statement has several mistakes, which one is reported is not specified.

## 8. Scripts

`script` runs a file of statements and prints their output. The exit status is
0 whatever the statements do.

## 9. Benchmark

`rng()` is `state = state * 48271 % 2147483647`, starting from 41, and gives
the new state. `n` is the number of rows and `customers = n // 50 + 10`. Lists:
`countries = [FR, DE, NG, JP, PE, NO, EG, EC, AU, CA]`,
`segments = [retail, wholesale, online]`,
`products = [lamp, desk, chair, shelf, clock, mirror, carpet, stool, "table, round", "sofa ""XL"""]`,
the last two written with their CSV quotes,
`words = [fast, late, gift, bulk, fragile, return, repeat, urgent]`.

1. Write `customers.csv`: header `id,country,segment,joined,limit`, then for
   each `id` from 1, `r = rng()`:
   `<id>,<countries[r % 10]>,<segments[r // 10 % 3]>,<date 2015-01-01 plus r // 30 % 3000 days>,<r // 90 % 9000 + 100>.<r % 90 + 10>`.
   The limit is empty when `r % 11 == 0`.
2. Write `events.csv`: header
   `id,day,customer,product,quantity,price,discount,express,note`, then for
   each `id` from 1 to `n`, `r = rng()`, `s = rng()`:
   - day: 2023-01-01 plus `id * 730 // (n + 1)` days
   - customer: `r % customers + 1`
   - product: `products[r // 1000 % 10]`
   - quantity: `s % 9 + 1`
   - price: `<s // 9 % 400 + 5>.<s // 4000 % 90 + 10>`
   - discount: empty when `s % 3 != 0`, else `<s // 7 % 20>.<s // 31 % 10>0`
   - express: `true` when `r % 5 == 0`, else `false`
   - note: `<words[s // 11 % 8]> <words[r // 13 % 8]> <r // 17 % 1000>`
   - when `id % 499 == 0` the quantity is the text `many`
3. Run this script:

   ```text
   read "customers.csv" (id int required, country str required, segment str, joined date, credit dec) as customers;
   read "events.csv" (id int required, day date required, customer int required, product str, quantity int required, price dec required, discount dec, express bool, note str) as raw;
   write raw to "events.acol";
   write customers to "customers.acol" group 5000;
   open "events.acol" as events;
   stats events;
   show from events | where day >= @2023-06-01 and day < @2023-07-01 | derive net = quantity * price - coalesce(discount, 0.00) | group product agg orders = count(), units = sum(quantity), revenue = sum(net) | sort revenue desc;
   show from events | join customers on customer == id | group country, segment agg orders = count(), buyers = distinct(customer), average = avg(quantity * price) | sort country, segment;
   let monthly = from events | derive month = month_start(day), amount = quantity * price | group month, product agg revenue = sum(amount), best = max(amount) | window by product order month derive previous = lag(revenue, 1), so_far = running_sum(revenue) | derive growth = float(revenue) / float(previous) - 1.0;
   show from monthly | where growth > 0.05 | sort growth desc, month, product | limit 20;
   save from monthly | sort month, product to "monthly.csv";
   show from events | where contains(note, "urgent") and express and price between 100.00 and 200.00 | select id, day, upper(product) as product, price | sort price desc, id | limit 15;
   show from events | where discount is null | agg rows = count(), units = sum(quantity), first_day = min(day), last_day = max(day);
   show from customers | join anti events on id == customer | group country agg idle = count() | sort idle desc, country;
   let big = from events | derive amount = quantity * price | group customer agg spent = sum(amount), last = max(day) | sort spent desc, customer | limit 1000;
   show from big | join customers on customer == id | where spent > coalesce(credit, 500.00) | window by country order spent desc derive place = rank() | where place <= 2 | select country, place, customer, spent, last, credit | sort country, place, customer;
   show from events | derive tag = substr(note, 0, 6), weekend = weekday(day) >= 5 | group tag, weekend agg n = count(), mean = avg(price) | sort n desc, tag, weekend | limit 12;
   show from events | where id in (1, 77, 500, 1999, 123456) or note == "gift gift 7" | distinct product | select product, id, text(day) + "/" + note as label;
   show from events | where day == @2024-02-29 | derive size = if(quantity >= 7, "large", if(quantity >= 4, "medium", "small")) | group size agg n = count(), least_price = min(price), spread = greatest(dec(1), max(price)) | sort size;
   save from events | sort note, id | limit 5000 to "sorted.csv";
   counters;
   ```

   `greatest(dec(1), max(price))` is not a plain aggregate, so that statement
   prints `error: type`. The script keeps it on purpose.
4. Read `events.acol`, `customers.acol`, `monthly.csv` and `sorted.csv` back
   as bytes and compute the CRC-32 of the four in a row.

`rejected` is that of the events. `checksum` is the 64-bit FNV-1a hash of all
that the script printed: start from 14695981039346656037, and for each byte
XOR it in and multiply by 1099511628211, wrapping. Both print as unsigned
decimals.

```text
columnar_pipeline rows=<n> rejected=<n> stored=<bytes of events.acol> files=<crc> checksum=<hash>
```

## 10. Rules For Each Version

- **Ordinary Rust** is what a competent Rust programmer writes from this file
  with the standard library and common crates. It uses the same methods as the
  Aura version: expressions a column at a time, groups numbered column by column,
  joins by a counting sort of those numbers, one stable sort for each key, and a
  CRC-32 with one table.
- **Expert Rust** may change every data structure, algorithm and dependency,
  use `unsafe` and SIMD, and use one thread. It keeps the file format, the
  language and the output.
- **Aura** follows the same file in ordinary Aura with contracts.
- Every version runs on one thread.
- No dataframe library, query engine or columnar file library may be linked.

## 11. Settled Cases

These follow from the text above or settle what it leaves open. Every version
does the same.

- **CSV.** The header is the first record that is not an empty line. `\r` ends a
  line only before `\n`. A quoted number, date or `bool` is read like an unquoted
  one. The empty text in quotes satisfies `required`. A null in output with one
  column is an empty line.
- **Files.** `write` with `group 0` is error `type`. A chunk whose range is
  outside the file is `corrupt` when the file is opened. Bad contents with a good
  CRC are `corrupt` too, and so is a date out of range. Each pipeline opens the
  file again by its name, so a file that is gone is `io`.
- **Statements.** An empty statement and one without its `;` are `syntax`. A
  type that does not exist, in `read`, is `type`. `join left on ...` joins a table
  called `left`.
- **`null`.** Only the word itself has no type. It takes that of the other
  operand; after `date +` it is an `int` and after `date -` a `date`. If all
  operands are `null` the error is `type`. `between` with any null is null.
- **Numbers.** Values in an `in` list are converted when the statement is checked,
  and an overflow there is reported then. An `int` times 100 must fit 64 bits; of
  `dec * dec` only the rounded result must. The smallest `int` `% -1` is 0.
  `dec` of a `float` is `type`. A negative zero prints as `-0.000000`.
- **Aggregates.** Only the final value of `sum` and `total` must fit, but every
  row's of `running_sum`. The sum inside `avg` never overflows. An expression
  that is not an aggregate, in the place of one, is `type`; an unknown or a window
  function there is `no such function`, and the reverse for windows.
- **Stages.** One `window` may define a name twice, and the last one stays.
  A name is in a stage wherever it stands: as the target of a definition, after
  `as`, or as a right join key. Names of functions and tables are not columns.

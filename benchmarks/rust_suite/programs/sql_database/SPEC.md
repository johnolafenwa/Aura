# SQL Database Specification

A single-user SQL database in one process: a parser, a planner, an executor,
B+trees in 4,096-byte pages, and a write-ahead log. This file is the only
source for each version. Two versions that follow it print the same bytes for
the same input, including the page and frame counts.

All integers in files are little-endian unless this file says otherwise. All
code here is written for the suite. It copies no other project.

## 1. Command Line

```text
sql_database <n>  <dir>            the benchmark of section 11, then its result line
sql_database script <file> <dir>   run a script (section 10)
```

`<dir>` exists. The database is `<dir>/data.db` and `<dir>/data.wal`. The
benchmark removes both files first. `script` keeps them if they exist.

## 2. Values

| Type | Range | Printed as |
| --- | --- | --- |
| `NULL` | | `NULL` |
| `INTEGER` | signed 64-bit | decimal digits |
| `DECIMAL` | signed 64-bit count of hundredths | `-12.05`, always two digits after the point |
| `TEXT` | UTF-8 | its bytes |

There is no floating point and no boolean. A comparison gives `1`, `0` or `NULL`.

**Arithmetic.** `+ - * / %` and unary `-` take numbers. A `TEXT` operand is
error `type`. A `NULL` operand gives `NULL`, checked before the type of the
other operand. If either operand is `DECIMAL`, the other is converted by
multiplying by 100 and the result is `DECIMAL`.

- `DECIMAL * DECIMAL` is the product of the two counts divided by 100.
- `DECIMAL / DECIMAL` is the left count times 100 divided by the right count.
- Both round half away from zero.
- `INTEGER / INTEGER` truncates toward zero. `INTEGER % INTEGER` has the sign
  of the left operand. `%` with a `DECIMAL` is error `type`.
- Division or remainder by zero gives `NULL`.
- Any 64-bit overflow, in a conversion or an intermediate product too, is
  error `overflow`. The smallest integer divided by -1 overflows; its
  remainder is 0.

**Order.** `NULL` sorts first, then numbers by exact numeric value, then text
by bytes. `INTEGER` 2 equals `DECIMAL` 2.00. The comparison of an integer and
a decimal never overflows. Sorting, `DISTINCT`, `GROUP BY`, `UNION`,
`COUNT(DISTINCT)` and hash joins use this order's equality, where `NULL`
equals `NULL`, except that a `NULL` join key matches nothing.

**Truth.** A number is true when it is not zero. `NULL` is unknown. Text used
as a condition is error `type`. `AND`, `OR` and `NOT` use three-valued logic
and give `1`, `0` or `NULL`. `AND` does not evaluate its right side when the
left is false, and `OR` does not when the left is true.

## 3. Lexical Rules

- Spaces, tabs, carriage returns and newlines separate tokens. `--` starts a
  comment that runs to the end of the line.
- A name starts with an ASCII letter or `_` and continues with letters,
  digits and `_`. Keywords and names ignore ASCII case. Names are stored in
  lower case.
- The reserved words, which cannot be names: `and as asc begin between by
  case cast check checkpoint commit create default delete desc distinct drop
  else end exists explain from group having in index insert into is join key
  left like limit not null offset on or order primary rollback select set
  table then union unique update values when where`.
- An integer literal is digits. A decimal literal is digits, a point, and one
  or two digits. More digits after the point are error `syntax`. A literal
  out of range is error `overflow`.
- A text literal is in single quotes. Two single quotes stand for one.
- Symbols: `( ) , . ; * + - / % = != <> < <= > >= ||`. `<>` means `!=`.
- Anything else is error `syntax`.

## 4. Statements

Brackets mark optional parts and `...` a repeated, comma-separated part.

```text
CREATE TABLE t (column ...)
  column: name INTEGER|DECIMAL|TEXT [PRIMARY KEY] [NOT NULL] [UNIQUE]
          [DEFAULT literal] [CHECK (expr)]        the options in any order
CREATE [UNIQUE] INDEX i ON t (name ...)
DROP TABLE t
DROP INDEX i
INSERT INTO t [(name ...)] VALUES (expr ...) ...
INSERT INTO t [(name ...)] query
UPDATE t SET name = expr ... [WHERE expr]
DELETE FROM t [WHERE expr]
query
EXPLAIN query
BEGIN    COMMIT    ROLLBACK    CHECKPOINT

query:  select [UNION [ALL] select]... [ORDER BY expr [ASC|DESC] ...]
        [LIMIT expr [OFFSET expr]]
select: SELECT [DISTINCT] item ... [FROM source join...] [WHERE expr]
        [GROUP BY expr ...] [HAVING expr]
item:   *  |  source.*  |  expr [[AS] name]
source: t [[AS] name]  |  (query) [AS] name
join:   JOIN source ON expr  |  LEFT JOIN source ON expr
```

A statement ends at `;` or at the end of its text. `INTEGER`, `DECIMAL`,
`TEXT`, `ALL` and function names are ordinary names that the grammar
recognizes by position. After an expression or a source, an unreserved name is
an alias. After `UNION`, the name `all` means `ALL`.

**Expressions**, loosest first:

1. `OR`
2. `AND`
3. `NOT`
4. one of `= != < <= > >=`, `IS [NOT] NULL`, `[NOT] BETWEEN a AND b`,
   `[NOT] IN (expr ...)`, `[NOT] IN (query)`, `[NOT] LIKE pattern`. These
   associate to the left. The operands are of level 5.
5. `+ -`
6. `* / %`
7. `||`
8. unary `-`
9. a literal, `NULL`, `name`, `source.name`, `f(...)`, `(expr)`, `(query)`,
   `[NOT] EXISTS (query)`, `CASE [expr] WHEN expr THEN expr ... [ELSE expr]
   END`, `CAST(expr AS type)`

`NOT EXISTS` is `NOT` applied to `EXISTS`. A `-` directly before a literal is
still the unary operator, so the smallest integer cannot be written.

**Meaning.**

- `a BETWEEN b AND c` is `a >= b AND a <= c`, with `a` evaluated once.
- `a IN (...)` is `1` if an element equals `a`, otherwise `NULL` if `a` is
  `NULL` or an element is `NULL`, otherwise `0`. An empty query gives `0`.
- `LIKE` takes text. `%` matches any run, `_` one character, and ASCII letters
  match without case. There is no escape. A `NULL` operand gives `NULL`; a
  number is error `type`.
- `||` joins the printed forms of its operands. `NULL` gives `NULL`.
- `CASE x WHEN y` compares with `=`. With no match and no `ELSE` it is `NULL`.
- `CAST` to `TEXT` gives the printed form. Text to a number parses an optional
  `-`, digits, and for `DECIMAL` an optional point with one or two digits; any
  other text is error `type`. `DECIMAL` to `INTEGER` truncates toward zero.
  `NULL` stays `NULL`.
- A scalar `(query)` gives its first row's column, or `NULL` with no rows. It
  must have one column, as must `IN (query)`, or the error is `columns`.
- A subquery in an expression cannot see the outer query's columns. Each one
  is run once, when the statement first needs it or before it starts.

**Functions.** The wrong number of arguments or an unknown name is error
`no such function`. Except for `COALESCE` and `NULLIF`, a `NULL` argument
gives `NULL`.

| Function | Result |
| --- | --- |
| `ABS(x)` | absolute value of a number |
| `LENGTH(s)` | characters (Unicode scalars) in a text |
| `LOWER(s)`, `UPPER(s)` | ASCII case change |
| `SUBSTR(s, start, count)` | characters from `start`, counted from 1. Characters before the first and after the last are skipped, so `SUBSTR('abc', 0, 2)` is `a`. A negative count is 0. |
| `REPLACE(s, a, b)` | every `a` replaced with `b`, left to right; `s` when `a` is empty |
| `INSTR(s, a)` | position of the first `a`, from 1, or 0 |
| `TRIM(s)` | without leading and trailing spaces |
| `COALESCE(a, ...)` | first argument that is not `NULL`; at least 1 argument |
| `NULLIF(a, b)` | `NULL` when `a = b`, else `a` |

A text function given a number, or `ABS` given text, is error `type`. `start`
and `count` are integers.

**Aggregates**: `COUNT(*)`, `COUNT(x)`, `COUNT(DISTINCT x)`, `SUM(x)`,
`AVG(x)`, `MIN(x)`, `MAX(x)`. They skip `NULL`. With no values, `COUNT` is 0
and the others are `NULL`. `SUM` adds as `+` does. `AVG` is always `DECIMAL`:
the sum in hundredths divided by the count, rounded half away from zero.
`SUM` and `AVG` of text are error `type`. An aggregate inside an aggregate, or
in `WHERE`, `ON` or `GROUP BY`, is error `aggregate`.

**Select.** A select is grouped if it has `GROUP BY`, `HAVING` or an
aggregate. Without `GROUP BY` it has exactly one group, even with no rows.
A column outside an aggregate takes its value from the group's first row, or
`NULL` when there is none. `GROUP BY` accepts expressions; an integer literal
there is an output position and an unqualified name that is not a source
column may be an output alias.

`ORDER BY` accepts, in this order of trial: an integer literal, which is an
output position; a name that is an output alias; any expression over the
sources. After a `UNION`, only the first two, where the aliases are those of
the first select. Selects joined by `UNION` need equal column counts, or
error `columns`. They combine from left to right, and `UNION` without `ALL`
removes duplicates from everything so far. With `DISTINCT`, `ORDER BY`
accepts only the first two forms. A wrong position is error `no such column`.

`LIMIT` and `OFFSET` are constant integers. A negative `LIMIT` means no limit
and a negative `OFFSET` means 0.

**Output columns of a derived table** are named by alias, else by the column
name if the item is a column, else `column<k>` with `k` from 1. `*` expands to
every column of every source, in order.

## 5. Row Order

Without `ORDER BY`, rows come in the order the plan makes them:

- a table scan and a `rowid` range go by ascending rowid
- an index search goes by index key, then rowid
- a join goes through the left rows in order, and for each through its matches
- a hash join's matches are in the right source's scan order
- groups come in the order of their first row
- `DISTINCT` and `UNION` keep the first of equal rows
- `ORDER BY` is stable, and `DESC` reverses the comparison, not the ties

`UPDATE` and `DELETE` first collect the rowids that match, in plan order, and
then change them in that order. `UPDATE` computes all new values of a row
from its old values. `INSERT ... query` finishes the query before it inserts.

## 6. Tables And Constraints

A table has at most one `PRIMARY KEY`; a second is error `syntax`. An `INTEGER PRIMARY KEY` column is the
rowid. Inserting `NULL` there takes the largest rowid plus one, or 1 in an
empty table. A `PRIMARY KEY` on another type is `NOT NULL UNIQUE`. Other
tables get a hidden rowid by the same rule.

`UNIQUE`, and a `PRIMARY KEY` that is not the rowid, make an index named
`<table>_<column>`. A unique index allows any number of rows that hold a
`NULL` in it.

A value stored in a column must fit its type. `INTEGER` goes into `DECIMAL`
by conversion, `DECIMAL` goes into `INTEGER` only when it is whole, and
anything else is error `type`. A column left out of an `INSERT` gets its
`DEFAULT`, or `NULL`. A `DEFAULT` literal may have a `-` in front.

For each row the checks run in this order: value types in column order, `NOT
NULL` in column order (error `not null`), `CHECK` in column order (error
`check`; only false fails), the rowid (error `unique`), then unique indexes in
creation order (error `unique`). A new rowid equal to the row's own is
allowed in `UPDATE`.

An `UPDATE` changes rows one at a time: it checks and writes one row, then the
next. A row's old index entries are removed only when the entry changes.

## 7. Errors

An error prints `error: <code>`. The codes are:

`syntax`, `no such table`, `no such column`, `ambiguous column`,
`no such index`, `no such function`, `already exists`, `columns`, `type`,
`overflow`, `not null`, `check`, `unique`, `aggregate`, `too large`,
`transaction`, `corrupt`, `io`.

- `columns`: a wrong number of values or output columns, or a column named
  twice in `CREATE TABLE`, `CREATE INDEX` or an `INSERT` list.
- `already exists`: a table or index name in use. Tables and indexes share
  their names.
- `too large`: an encoded row over 1,024 bytes or an index key over 512.
- `transaction`: `BEGIN` or `CHECKPOINT` inside a transaction, `COMMIT` or
  `ROLLBACK` outside one.

A failed statement outside a transaction changes nothing. A statement that
fails with any error except `syntax` and `transaction` inside a transaction
rolls the whole transaction back and ends it. Names and column counts are
checked before any row is read. The order of errors within that check is not
specified.

## 8. Planning

There is no reordering: sources are joined from left to right.

`WHERE` is split at its top-level `AND`s into conjuncts. The `ON` of each
inner `JOIN` is split too and its conjuncts are added after those of `WHERE`,
in join order. A `LEFT JOIN` keeps its own `ON` conjuncts.

For source `k`, the candidates are the shared conjuncts, or for the right side
of a `LEFT JOIN` its own. `a BETWEEN b AND c` counts as `a >= b` then
`a <= c`. A candidate is usable when it is `col op expr` or `expr op col` with
`op` one of `= < <= > >=`, `col` a column of source `k`, and `expr` refers
only to sources before `k`. If both sides qualify, the left column is used.
The first rule that applies gives the access path:

1. An equality on the rowid column.
2. An index whose first one or more columns have equalities. The most leading
   equalities wins, then a unique index, then one whose next column has a
   range, then the older index.
3. A range on the rowid column.
4. The oldest index whose first column has a range.
5. For `k > 0`, a hash join on every usable equality whose `expr` refers to at
   least one source.
6. A scan.

For each column the first usable equality is used, and in a range the first
lower and the first upper bound. A derived table has only rules 5 and 6. A
value looked up in a rowid or an index is converted to the column's type. An
equality with a value that cannot be converted exactly, or a bound that is
`NULL`, matches nothing. A bound of `DECIMAL` for an `INTEGER` column is
rounded so that no match is lost, and a bound of the other kind, text against
a number, is dropped.

Every conjunct is still tested. A shared conjunct is tested as soon as all the
sources it refers to are joined, but one that refers to the right side of a
`LEFT JOIN` or to nothing is tested after every join up to that source, on
the row with `NULL`s when there was no match. A conjunct without sources is
tested at the first source.

`UPDATE` and `DELETE` plan their `WHERE` the same way with one source.

`EXPLAIN` prints one line per step:

```text
scan <name>
rowid <name> eq
rowid <name> range
index <name> <index> eq=<count> range=<0 or 1>
hash <name> keys=<count>
```

with `<name>` the source's alias or table name, one line per source of each
select in order, each `LEFT JOIN` line followed by ` left`. After a select's
sources come `group` and `distinct` when they apply. After all selects come
`union` once if there is any `UNION`, then `sort` and `limit`. A derived
table's own lines come before the line of the source. Subqueries in
expressions are not shown. A select without sources prints `row`.

## 9. Storage

### Pages

The database is an array of 4,096-byte pages, numbered from 0. All pages stay
in memory while it is open. Page 0 is the header:

| Offset | Size | Field |
| ---: | ---: | --- |
| 0 | 8 | `AURASQL1` |
| 8 | 4 | number of pages, page 0 included |
| 12 | 4 | first free page, or 0 |
| 16 | 4 | number of free pages |
| 20 | 4 | root page of the catalog |
| 24 | 4 | catalog sequence: the last catalog rowid used |

The rest is zero. A new database has two pages: the header, and page 1, an
empty table leaf that is the catalog.

A tree page:

| Offset | Size | Field |
| ---: | ---: | --- |
| 0 | 1 | kind: 1 table interior, 2 table leaf, 3 index interior, 4 index leaf |
| 1 | 1 | zero |
| 2 | 2 | number of cells `n` |
| 4 | 2 | start of the cell area, 4096 when empty |
| 6 | 2 | dead bytes inside the cell area |
| 8 | 4 | leaf: the next leaf, or 0. Interior: the rightmost child |
| 12 | 2`n` | offset of each cell, in key order |

Cells are written downward from the end of the page. A free page holds kind 5
and, at offset 8, the next free page or 0. Freeing pushes on the front of the
list. Allocating takes the front of the list, or adds a page at the end. A
newly allocated page is zeroed first.

| Page kind | Cell |
| --- | --- |
| table leaf | rowid (8), row length (2), row |
| table interior | rowid (8), child page (4) |
| index leaf | key length (2), key |
| index interior | child page (4), key length (2), key |

The child of an interior cell holds the keys less than or equal to the cell's
key. The rightmost child holds the rest.

### Rows And Keys

A row is its columns in order: a tag byte, 0 `NULL`, 1 a number, 2 text. A
number is the 64-bit value zigzag-encoded, `(v << 1) ^ (v >> 63)`, as a
varint: seven bits a byte, low bits first, the high bit set on all but the
last. Text is a varint byte length and the bytes. The rowid column is stored as
`NULL`.

An index key is the encoding of each column followed by that of the rowid, and
keys compare as bytes. `NULL` is `00`. A number is `01` and the 64-bit value
with its sign bit flipped, big-endian. Text is `02`, its bytes with each `00`
written as `00 ff`, then `00 00`. The rowid is the eight flipped big-endian
bytes without a tag.

### Tree Changes

**Insert.** Descend from the root. In an interior page take the first cell
whose key is at least the new key, or else the rightmost child. In the leaf,
the cell goes before the first larger key.

A page has room when `12 + 2(n + 1)` plus the new cell's size is at most the
start of the cell area. If it has no room but would with the dead bytes
counted, compact it first: rewrite the cells from the end of the page in key
order, the first cell highest, with no dead bytes. Otherwise split.

**Split.** Take the page's cells and the new one in key order, `m` in all,
with sizes that include the 2-byte offset. The page keeps the left part and a
newly allocated page gets the right part.

- If the page is the last at its level, and the new cell is the last, the left
  part is every cell but the new one.
- Otherwise the left part is the shortest prefix whose size is at least half
  of the total, but at most `m - 1` cells.

Both pages are rewritten in key order, as when compacting.

- Leaf: the right page takes over the old next link, and the left page links
  to the right. The separator is the left part's last key.
- Interior: the left part's last cell is removed. Its key is the separator and
  its child becomes the left page's rightmost child. The right page keeps the
  old rightmost child. This needs at least one cell on each side afterwards:
  if the left part has one cell, it takes a second one from the right.

In the parent, the pointer that led to the page now leads to the right page,
and a cell with the separator and the left page is inserted before it, which
may split the parent. When the root splits, its left part moves to another
newly allocated page, allocated after the right page, and the root becomes an
interior page with one cell for it and the right page as the rightmost child.
So a root never changes its number. A leaf root's new left page links to the
right page.

**Interior insert with a changed pointer.** First change the pointer in place,
then insert the cell. If the page splits, the pointer moves with its cell.

**Delete.** Remove the cell's offset and add its size to the dead bytes. If
the cell was the last one left on the page, reset the cell area to 4096 and
the dead bytes to 0. Pages are never merged or freed by a delete, and
separators stay.

**Replace.** A row that changes under the same rowid is written over the old
one when its length is the same. Otherwise it is deleted and inserted.

**Drop.** Pages are freed children first, from left to right, then the page
itself. `DROP TABLE` frees the table's tree, then its indexes in creation
order.

### Catalog

The catalog is a table tree. Its rows are `kind` (number: 1 table, 2 index),
`name`, `table`, `root` (number) and `definition` (text). A new entry's rowid
is the catalog sequence plus one. The definition of a table is the text of its
`CREATE TABLE` statement from `CREATE` up to but not including the `;` and any
space before it, and of an index likewise. The definition of an index made by
`UNIQUE` or `PRIMARY KEY` is empty. Creating a table allocates its root, adds
its entry, then does the same for each index. `CREATE INDEX` on a table with
rows adds the entry, then inserts the keys in rowid order. Dropping deletes
the table's entry and then its indexes' entries, after freeing their pages.

### Write-Ahead Log

`data.wal` starts with 16 bytes: `AURAWAL1`, then a salt (4) and zero (4). It
is followed by frames:

| Offset | Size | Field |
| ---: | ---: | --- |
| 0 | 4 | page number |
| 4 | 4 | the number of pages after this commit in a commit's last frame, else 0 |
| 8 | 4 | salt |
| 12 | 4 | CRC-32 of the 12 bytes before and the page |
| 16 | 4096 | page |

CRC-32 is the common one: reflected polynomial `EDB88320`, initial value and
final XOR all ones.

- **Commit** appends one frame for each page that the transaction changed, in
  ascending page number, and hands them to the operating system. It does not
  wait for the disk. A transaction that changed no page writes nothing. A page
  that was written with the bytes it already had still counts as changed.
- **Rollback** restores the changed pages from their committed contents.
- **Checkpoint** writes all pages to `data.tmp`, syncs it, renames it to
  `data.db`, and starts a new log with the salt plus one.
- **Open** reads `data.db` if there is one, then the log. Frames count while
  they are whole, their salt matches the header and their checksum is right.
  Those up to the last commit frame are applied. The log is cut after that
  frame, and later commits append there. With neither file, a new database is
  made with salt 1, and its two pages are the first commit.

A `data.db` that is not a whole number of pages, or lacks its magic bytes, is
error `corrupt`. A missing or damaged log header is an empty log with salt 1.

## 10. Scripts

A script is lines of text. A line that starts with `.` between statements is a
directive. Otherwise text collects until a line ends with `;`, and is then run
as one statement. Blank lines and lines that start with `--` between
statements are skipped.

| Statement | Prints |
| --- | --- |
| query | one line per row, values separated by a vertical bar |
| `INSERT`, `UPDATE`, `DELETE` | `ok <rows changed>` |
| other | `ok` |

| Directive | Effect |
| --- | --- |
| `.reopen` | forget everything in memory, without a commit, and open again |
| `.cut <bytes>` | remove that many bytes from the end of the log, or all of it when it is shorter, then `.reopen` |
| `.stats` | print `pages=<pages> free=<free pages> frames=<frames in the log>` |
| `.check` | print `ok` if every tree is sound and every index matches its table, else `error: corrupt` |

`.check` tests that keys ascend in every page and stay within the separators
above, that all leaves of a tree are at one depth and linked in order, that
each index has exactly the entries its table's rows need, and that every page
is in exactly one tree or the free list.

## 11. Benchmark

Every step is SQL text that goes through the parser. No version may keep
parsed statements or plans between statements.

`rng()` is `state = state * 48271 % 2147483647`, starting from 97, and gives
the new state. `n` is the number of orders. `customers = n // 10 + 10` and
`products = n // 20 + 20`. Calls to `rng()` happen in the order written.
`words = [red, blue, green, small, large, round, flat, heavy]` and
`cities = [paris, lagos, tokyo, lima, oslo, cairo, quito, perth]`.

1. Create, in order:

   ```sql
   CREATE TABLE customers (id INTEGER PRIMARY KEY, name TEXT NOT NULL, city TEXT, balance DECIMAL NOT NULL DEFAULT 0, email TEXT UNIQUE);
   CREATE TABLE products (id INTEGER PRIMARY KEY, sku TEXT NOT NULL UNIQUE, category TEXT, price DECIMAL NOT NULL, stock INTEGER CHECK (stock >= 0));
   CREATE TABLE orders (id INTEGER PRIMARY KEY, customer INTEGER NOT NULL, day INTEGER NOT NULL, status TEXT NOT NULL, total DECIMAL);
   CREATE TABLE items (id INTEGER PRIMARY KEY, order_id INTEGER NOT NULL, product INTEGER NOT NULL, qty INTEGER NOT NULL, price DECIMAL NOT NULL);
   CREATE INDEX products_category ON products (category);
   CREATE INDEX orders_customer ON orders (customer, day);
   CREATE INDEX items_order ON items (order_id);
   ```

2. `BEGIN`. Insert the customers with ids from 1, ten rows to a statement and
   the rest in a last one. For each, `r = rng()`:
   `INSERT INTO customers (id, name, city, email) VALUES (<id>, '<words[r % 8]> <words[r // 8 % 8]>', '<cities[r // 64 % 8]>', 'user<id>@example.com'), ...`.
   Insert the products the same way, `r = rng()`:
   `INSERT INTO products VALUES (<id>, 'sku-<r % 100000>-<id>', '<words[r // 7 % 8]>', <r % 90 + 10>.<r // 90 % 90 + 10>, <r // 8100 % 500 + 500>), ...`.
   `COMMIT`.
3. For each order `o` from 1 to `n`:
   - `c = rng() % customers + 1`, `day = o * 365 // n`,
     `lines = rng() % 4 + 1`
   - `BEGIN`
   - `INSERT INTO orders VALUES (<o>, <c>, <day>, 'new', NULL)`
   - for each line: `p = rng() % products + 1`, `q = rng() % 5 + 1`, then
     `INSERT INTO items (order_id, product, qty, price) SELECT <o>, id, <q>, price FROM products WHERE id = <p>`, then
     `UPDATE products SET stock = CASE WHEN stock >= <q> THEN stock - <q> ELSE stock + 500 END WHERE id = <p>`
   - `UPDATE orders SET total = (SELECT SUM(qty * price) FROM items WHERE order_id = <o>), status = 'paid' WHERE id = <o>`
   - `UPDATE customers SET balance = balance + (SELECT total FROM orders WHERE id = <o>) WHERE id = <c>`
   - `ROLLBACK` when `o % 20 == 0`, else `COMMIT`
   - when `o == n // 2`, `CHECKPOINT` after that
4. For each `k` from 0 to `n // 2 - 1`, `r = rng()`, run one query by `k % 5`:
   - 0: `SELECT name, city, balance FROM customers WHERE email = 'user<r % customers + 1>@example.com'`
   - 1: `SELECT o.id, o.day, o.total FROM orders o WHERE o.customer = <r % customers + 1> AND o.day BETWEEN <r // 1000 % 300> AND <r // 1000 % 300 + 60> ORDER BY o.total DESC, o.id LIMIT 5`
   - 2: `SELECT o.id, p.sku, i.qty * i.price AS amount FROM orders o JOIN items i ON i.order_id = o.id JOIN products p ON p.id = i.product WHERE o.id = <r % n + 1> ORDER BY amount, p.sku`
   - 3: `SELECT COUNT(*), MIN(price), MAX(price), AVG(price) FROM products WHERE category = '<words[r % 8]>' AND price > <r // 8 % 90 + 10>` when `k % 25 == 3`, else `SELECT status, total FROM orders WHERE id = <r % n + 1>`
   - 4: `UPDATE customers SET city = '<cities[r % 8]>' WHERE id = <r // 8 % customers + 1> AND balance > 0`
5. Run these eight, in order:

   ```sql
   SELECT c.city, COUNT(*) AS orders, SUM(o.total) AS revenue FROM orders o JOIN customers c ON c.id = o.customer GROUP BY c.city ORDER BY revenue DESC;
   SELECT p.category, SUM(i.qty) AS units, SUM(i.qty * i.price) AS revenue, COUNT(DISTINCT i.order_id) FROM items i JOIN products p ON p.id = i.product GROUP BY p.category HAVING SUM(i.qty) > 10 ORDER BY 1;
   SELECT p.id, p.sku, COUNT(i.id) FROM products p LEFT JOIN items i ON i.product = p.id AND i.qty >= 4 GROUP BY p.id ORDER BY 3 DESC, 1 LIMIT 10;
   SELECT day / 30 AS month, COUNT(*), AVG(total), MAX(total) FROM orders WHERE status = 'paid' GROUP BY month ORDER BY month;
   SELECT t.city, MAX(t.spent), COUNT(*) FROM (SELECT c.id AS id, c.city AS city, SUM(o.total) AS spent FROM customers c JOIN orders o ON o.customer = c.id GROUP BY c.id) t WHERE t.spent > (SELECT AVG(total) FROM orders) GROUP BY t.city ORDER BY t.city;
   SELECT DISTINCT UPPER(SUBSTR(name, 1, 4)) || '-' || city AS tag FROM customers WHERE name LIKE '%r%d%' ORDER BY tag LIMIT 20;
   SELECT id FROM customers WHERE id NOT IN (SELECT customer FROM orders) UNION SELECT id FROM customers WHERE balance > 5000 ORDER BY 1 LIMIT 50;
   SELECT CASE WHEN total < 100 THEN 'small' WHEN total < 500 THEN 'medium' ELSE 'large' END AS size, COUNT(*), SUM(total) FROM orders GROUP BY size ORDER BY size;
   ```

6. `DELETE FROM items WHERE order_id <= <n // 4>`, then
   `DELETE FROM orders WHERE id <= <n // 4>`, then
   `CREATE INDEX items_product ON items (product, qty)`.
7. Take the page and frame counts, reopen as `.reopen` does, run `.check`,
   then `SELECT COUNT(*), SUM(total) FROM orders` and
   `SELECT product, SUM(qty) FROM items WHERE product <= 20 GROUP BY product`.

`statements` counts the SQL statements run. `rows` counts the rows that
queries returned. `checksum` is the 64-bit FNV-1a hash of everything a script
would have printed for these statements, each line with its newline: start
from 14695981039346656037, and for each byte XOR it in and multiply by
1099511628211, wrapping. It is printed as an unsigned decimal. An unexpected
error or a failed `.check` ends the program with status 1.

```text
sql_database orders=<n> statements=<count> rows=<count> pages=<pages> frames=<frames> checksum=<hash>
```

## 12. Rules For Each Version

- **Ordinary Rust** is what a competent Rust programmer writes from this file
  with the standard library and common crates. It uses the same methods as the
  Aura version: hash tables for joins, groups, `DISTINCT` and `IN`, expressions
  evaluated from their tree, and a CRC-32 with one table.
- **Expert Rust** may change every data structure, algorithm and dependency,
  use `unsafe` and SIMD, and use one thread. It keeps the file formats, the
  parsing of each statement, and the output.
- **Aura** follows the same file in ordinary Aura with contracts.
- Every version runs on one thread.
- No embedded database, SQL parser or storage engine may be linked.

## 13. Settled Cases

These follow from the text above or settle what it leaves open. Every version
does the same.

- **Words.** A statement is split into tokens before any of it is parsed. `1abc`
  is `1` with the alias `abc`. A number with more than two digits after the point
  is `syntax`, and so is an option that a column has twice. `*` and `DISTINCT`
  stand only inside `COUNT`; elsewhere they are `syntax`.
- **Names.** `ORDER BY` and `GROUP BY` find output names first, also those of
  plain columns, and the first match wins. `column<k>` is not such a name.
  `HAVING` does not see output names. An aggregate in `ORDER BY` groups the
  query. After `UNION` or with `DISTINCT`, `ORDER BY` can name outputs only, and
  anything else is `no such column`. `x.*` for an unknown `x` is `no such table`
  and `x.c` is `no such column`. `ON` sees the sources up to its own.
- **`LIMIT`.** Its value is a constant expression, and one that is null or not an
  integer is `type`. A limit never stops the evaluation of rows early.
- **Evaluation.** An `IN` list stops at the first match and `COALESCE` at the first
  value. Other functions evaluate all arguments, then check for null, then types.
  `BETWEEN` skips the high bound when the low test is false. `INSTR(s, '')` is 1.
  `MIN` and `MAX` keep the first of equal values. If an `UPDATE` sets a column
  twice, the last one stays.
- **Changes.** `INSERT ... VALUES` evaluates every row before it adds the first. The
  rowid is given after the types are converted and before `NOT NULL` and `CHECK`.
  A key that is too large is reported for each index, just before that index's
  uniqueness; a row that is too large, after all of them.
- **Planning.** A range on an index skips nulls. Conditions run in the order in
  which they were written, and derived tables before the join.
- **Files.** An empty `data.db` is `corrupt`. A log whose header is damaged is
  replaced by an empty one with salt 1. An index entry is changed by a deletion
  and then an insertion. The log can grow to hundreds of megabytes, so it is read
  a frame at a time.
- **Scripts.** A statement ends with a `;` that is last on its line. Text that is
  left at the end runs too. Two statements on one line and a lone `;` are
  `syntax`, and so is an unknown directive. `.reopen` and `.cut` print nothing. A
  database that cannot be opened prints the error and the exit status is 1.

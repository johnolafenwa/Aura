# Experiment Tracker Specification

A tracker for machine learning experiments. It keeps projects, runs with
parameters, tags, metrics and artefacts in one directory, answers queries over
them, plans sweeps, and writes charts, tables and reports. This file is the
only source for each version. Two versions that follow it print the same bytes
and write the same files.

All fixed-size integers in files are little-endian. All code here is written
for the suite. It copies no other project.

## 1. Command Line

```text
experiment_tracker <runs> <dir>            the benchmark of section 13, then its result line
experiment_tracker script <file> <dir>     run a script (section 4)
```

`<dir>` exists. The store is the directory `<dir>/store`, made when it is not
there. File names in scripts are relative to `<dir>`. If the script can't be read, the program prints
`error: io` and ends with status 1. If the store can't be opened, it prints
`error: <code>` and ends with status 1. Otherwise the status is 0, whatever the
statements do.

## 2. Values And Text

A **number** in a parameter or a metric is a signed 64-bit count of
billionths, at most 10^18 of them either way, so at most 1,000,000,000. This
count is called its *units*. Its text is `-`, the whole part, and a point with
the fraction without zeros at its end, if there is one: `-0.05`, `3`, `1.25`.

A metric may also have the value **nan**.

A **real** is a 64-bit binary float. A number becomes a real as its units
converted to a float (nearest, ties to even) and divided by 1e9. Reals are used
in expressions, series, charts and statistics. Every calculation on reals in
this file is done in the written order, one operation at a time, without
fusing any. Its text is the value with six digits after the point (nearest,
ties to even on the exact value), without the zeros at its end, without the
point if nothing is left after it, and `0` in place of `-0`.

`r9(x)` is `x * 1e9` rounded to a whole number (ties to even), divided by 1e9.
Results of `log` and `exp` differ in the last bit between libraries, so they
always pass through it or through a rounding to units.

A **name** is an ASCII letter or `_`, then letters, digits and `_`, and also
`/` when a letter follows it. It has at most 100 bytes. Names of parameters,
tags and metrics are always kept and shown in ascending order of their bytes.
All text is compared by bytes.

A table is printed as CSV: a line with the column names, then a line for each
row, each ended by `\n`. A field is put in `"` when it is empty text or holds a
comma, a `"`, `\n` or `\r`, and a `"` inside is doubled. A missing value is an
empty field without quotes. Column names follow the same rule.

## 3. Projects, Runs And Sweeps

A **project** has a name. A **run** has a number from 1 up, a project, a name
(any text of at most 200 bytes), a state, a parent run or none, the time it
was created, the time it ended if it has, parameters, tags, metrics and
artefacts. States are `running`, `finished`, `failed` and `killed`. A number is
never used again, also after its run is deleted.

A **parameter** holds a number, a text or a bool. It is written once: setting it
again to an equal value does nothing, and to another is error `conflict`. A
**tag** holds text and can be replaced. A **metric** is a series of points, each
with a step (a whole number from 0 to 10^18) and a value. Steps in a series
ascend strictly.

An **artefact** has a name (text of 1 to 200 bytes) and versions from 1 up. Each
version is the SHA-256 of its contents and their size.

The store has a **clock** that starts at 0. A statement with `at TIME` moves it
to that time, which must not be below the clock. `start`, `finish` and `trial`
without `at` move it one up.

## 4. Scripts

A script is a sequence of statements, each ended by `;`. Spaces, tabs, `\r` and
`\n` separate tokens. `#` starts a comment to the end of the line. Tokens are:

- names. The longest name is taken. One of more than 100 bytes is error `range`.
- numbers: digits, then optionally a point and digits, then optionally `e` or
  `E`, a `+` or `-` or neither, and digits. A point or an `e` that is not
  followed that way is not part of the number. A number of digits alone is
  **whole**, and it is error `range` above 10^18. Any other number must be
  exactly a count of units of at most 10^18, or it is error `range`.
  Exponents of more than 4 digits are error `range`.
- texts in double quotes with the escapes `\"`, `\\`, `\n` and `\t`. A text
  that its line does not close, one with another escape, and one that is not
  UTF-8 is error `syntax`.
- the symbols `( ) , ; . = == != < <= > >= + - * / ~`.

Anything else is error `syntax`. After an error in a token the statement has
that error, and the script goes on after the next `;` that is outside a text and
a comment. This search starts at the byte after the bad token's first one, except for a
text, where it starts after its closing quote, or at the end of its line when it is
not closed. For a name or number that is too large it starts after the token.
A last statement without `;` is error `syntax`, also when it is empty text after
the last `;` other than white space and comments.

A statement prints its output, or `error: <code>` and a newline. A statement
that fails changes nothing.

```text
project NAME ;                                               ok
start NAME TEXT [in RUN] [at TIME] ;                         run=<n>
set RUN param NAME = LITERAL, ... ;                          ok
set RUN tag NAME = TEXT, ... ;                               ok
log RUN step WHOLE NAME = VALUE, ... ;                       ok
finish RUN [failed | killed] [at TIME] ;                     ok
delete RUN ;                                                 runs=<n>
artefact RUN TEXT ( from FILE | text TEXT ) ;                version=<n> size=<n> hash=<first 12 hex digits>
fetch RUN TEXT [version WHOLE] to FILE ;                     size=<n>
artefacts RUN ;                                              a table
show RUN ;                                                   section 5
tree NAME ;                                                  section 5
status ;                                                     section 5
runs NAME [where EXPR] [group ITEM, ...] [select ITEM, ...]
     [order EXPR [desc], ...] [limit WHOLE [offset WHOLE]] ; section 6
count NAME [where EXPR] ;                                    runs=<n>
compare RUN, ... [metrics NAME, ...] ;                       section 7
importance NAME of METRIC [where EXPR] ;                     section 7
series RUN NAME [SMOOTH] [points WHOLE] ;                    section 8
chart NAME metric NAME to FILE [where EXPR] [band EXPR] [SMOOTH] [points WHOLE]
     [log] [size WHOLE WHOLE] [title TEXT] ;                 section 9
report NAME to FILE [title TEXT] [by METRIC] ;               section 10
export NAME to FILE [where EXPR] ;                                   section 10
import FILE into NAME ;                                      section 10
sweep NAME on NAME METHOD over AXIS, ... ;                   section 11
trial NAME [at TIME] ;                                       section 11
advance NAME ;                                               section 11
trials NAME ;                                                section 11
checkpoint ;                                                 section 12
compact ;                                                    section 12
gc ;                                                         section 12
reopen ;                                                     section 12
tear WHOLE ;                                                 section 12
damage FILE WHOLE ;                                          section 12

LITERAL: [-] number | TEXT | true | false
VALUE:   [-] number | nan
METRIC:  metric.NAME [. STATISTIC]
SMOOTH:  smooth ( ema number | mean WHOLE | median WHOLE )
ITEM:    EXPR [as NAME]
METHOD:  grid | random WHOLE seed WHOLE
         | halving WHOLE seed WHOLE rounds WHOLE keep WHOLE by METRIC [highest]
AXIS:    NAME in ( LITERAL, ... ) | NAME from [-] number to [-] number [log | whole]
```

`RUN`, `TIME` and `WHOLE` are whole numbers. `FILE` is a text. Every word above
is a name to the reader of tokens, so a project may be called `where`.
Optional parts come in the order shown.

**Order of errors.** A bad token comes before all else. Then the statement is
read from left to right: `syntax` where it does not fit the grammar, `range`
where a number is outside its limits. A `LITERAL` or `VALUE` that is whole must
be at most 10^9. The other limits:

| Number | Limits |
| --- | --- |
| `points` | 3 to 100,000 |
| window of `mean` and `median` | 1 to 10,000 |
| `ema` | from 0 to below 1 |
| `size` | each 300 to 10,000 |
| trials of a sweep | 1 to 100,000 |
| `seed` | 1 to 2147483646 |
| `rounds` | 1 to 20 |
| `keep` | 2 to 100 |
| `version` | from 1 |
| N of `pN` | 0 to 100, and more than three digits is `no such field` |
| N of `tail(N)` | 1 to 10^9 |

An expression nested deeper than 100 levels is error `range`: a level is each open
`(` of any kind, `not` and unary `-`. Then everything that a statement
names is looked up in the order in which it is written, project, run, sweep or
metric: errors `no such project`, `no such run`, `no such sweep`,
`no such metric`. Then its expressions are checked in the order written (section
6). Then come the errors that its section gives, in the order given there.
Files are read before anything is changed, and written after all checks.

## 5. Changing And Showing Runs

- `project`: error `duplicate` when the name is taken.
- `start`: names a project, then the parent. Errors in order: a name of more than 200
  bytes is `range`; the parent is in another project, `conflict`; the parent is not
  `running`, `state`; the time is below the clock, `order`.
- `set`: the run is not `running`, `state`. Two equal names in one statement are
  `duplicate`. Then `conflict`, for `param`.
- `log`: `state`, then `duplicate` as in `set`, then `order` when the step is not above the
  last one of one of the metrics.
- `finish`: `state` when the run is not `running` or has a child that is, then `order`.
- `delete` takes the run and all runs below it. `state` when one of them is
  `running`. It prints how many it deleted.
- `artefact`: also for a run that has ended. A name that is empty or too long is
  `range`. A file that can't be read is `io`. When the contents
  equal those of the latest version under the name, there is no new version and nothing is
  written, and the output is that of the version that is there.
- `fetch`: the latest version, or the one given. `no such artefact` when it is not
  there. `corrupt` when the stored contents do not have the
  hash, `io` when they can't be read.
- `artefacts`: a table `name,version,size,hash` with 64 lowercase hex digits,
  by name and then version.

`show` prints lines: `run <n>`, `project <name>`, `name <text>`, `state <state>`,
`parent <n>` if there is one, `created <time>`, `ended <time>` if it has, then for
each parameter `param <name> <value>`, for each tag `tag <name> <value>`, for each
metric `metric <name> points=<n> nans=<n> last=<step>` with `points` the number of
all points and `last` the last step, and for each artefact name
`artefact <name> versions=<n>`. Texts in it are printed as a script writes them, in quotes
with the four escapes, except for the state. The text of a bool is `true` or `false`.

`tree` prints a line `<n> <name> <state>` for each run of the project, the name in
quotes, with two spaces in front for each run above it. A run is followed by its
children in ascending order of numbers, and so are the runs without a parent.

`status` prints one line:
`projects=<n> runs=<n> sweeps=<n> points=<n> segments=<n> stored=<n> logged=<n>`.
`points` counts the points of all runs, `stored` is the size of the segment files
in use and `logged` the size of the log.

## 6. Queries

### Expressions

Loosest first: `or`; `and`; `not`; one of `== != < <= > >=`, `~ TEXT`,
`in (LITERAL, ...)`, `is missing`, `is not missing`, which do not chain; `+ -`; `* /`;
unary `-`; and one of these:

```text
number | TEXT | true | false | (EXPR) | FUNCTION(EXPR, ...) | NAME
param.NAME | tag.NAME | metric.NAME [. STATISTIC]
```

The words `true false not` can't be a plain `NAME`, and `NAME` followed by `(` is a
function. `param`, `tag` and `metric` must be followed by a point.

A value is a real, a text, a bool or **missing**. A whole number becomes a real
as it is, any other one as its units do. Nothing in an expression can fail when it runs:

- `+ - * /` and unary `-` need reals. With anything else the result is missing. So is a
  result that is not finite, and any division by zero.
- `==` and the other comparisons are false when a side is missing or the
  sides are of different kinds, `!=` also. Texts compare by bytes. For bools the
  four orderings are false.
- `~` is true when the whole of a text fits the pattern: `*` stands for any characters or
  none, `?` for exactly one Unicode character, any other character for itself. It is false for
  other kinds.
- `in` is true when the value `==` one of the literals.
- `and`, `or` and `not` take every value but `true` as false.

| Function | Result |
| --- | --- |
| `abs(x)`, `sqrt(x)` | of a real; `sqrt` of a negative one is missing |
| `log10(x)` | `r9` of the logarithm; missing unless `x > 0` |
| `lower(t)` | ASCII letters in lower case |
| `length(t)` | the Unicode characters of a text |
| `coalesce(a, b, ...)` | the first that is not missing, of two or more |
| `if(c, a, b)` | `a` when `c` is true, else `b` |

A plain name is one of `id`, `name`, `state`, `parent`, `depth`, `created`,
`ended`, `duration` and `artefacts`. `parent` is missing without one. `depth` is the number of runs
above. `duration` is `ended` minus `created`, and both it and `ended` are missing before
the end. `artefacts` is the number of artefact names. `param.x`, `tag.x` and `metric.x` are missing when
the run does not have them.

**Statistics.** They use the points of a metric that are not `nan`, `m` of them.
`metric.x` is `metric.x.last`. All but `count` and `nans` are missing when `m` is 0.

| Statistic | Meaning |
| --- | --- |
| `count`, `nans` | `m`, and the number of `nan`s |
| `first`, `last`, `min`, `max` | values |
| `sum` | the exact sum of units as a real |
| `mean` | `sum` divided by `m` |
| `first_step`, `last_step` | steps, of points that are not `nan` |
| `min_step`, `max_step` | the step of the first point with that value |
| `std` | `sqrt(s / m)`, `s` the sum in step order, from 0, of `(x - mean) * (x - mean)` |
| `median` | of the sorted values the middle one, or the sum of the two in the middle as reals divided by 2 |
| `pN` | of the sorted values the one at position `max(ceil(N * m / 100), 1)`, counted from 1 |
| `at(N)` | the value of the last point with a step of at most `N` |
| `tail(N)` | the mean of the last `min(N, m)` points: their exact sum of units as a real, divided by their number |
| `area` | the sum in step order, from 0, of `(t - s) * (v + w) / 2` for points `(s, v)` and `(t, w)` that follow each other, `t - s` as an integer first |
| `slope` | `a / b` with `a` the sum of `(s - S) * (v - V)` and `b` the sum of `(s - S) * (s - S)`, both in step order from 0; `S` is the exact sum of the steps as a real divided by `m`, `V` the mean. Missing when `b` is 0. |

An unknown statistic is error `no such field`, and a known one with or without
its `(N)` where the table shows otherwise is `syntax`. Both are found while the statement is read.

`count`, `nans`, `first`, `last`, `min`, `max`, `sum`, `mean`, `first_step` and
`last_step` are known without reading the stored points (section 12), so damage to
those is not noticed. When an expression with any other one is calculated for a run, all points of that metric
are read, and damaged ones are error `corrupt` for the statement. `where` is calculated for every run; the other expressions
for the rows that they are needed for.

**Aggregates**: `count()`, the number of runs; `count(e)`, those where `e` is
not missing; and over the reals that `e` gives, in the order of the runs,
`sum(e)` from 0, `mean(e)` (the sum divided by their number), `min(e)`,
`max(e)`, `median(e)` as above and `std(e)` as above. Without reals they are missing, and so is a result that is
not finite.

**Checks**, walking the expression from left to right, a call before its
arguments: an unknown plain name is `no such field`, an unknown function
`no such function`, a wrong number of arguments `type`, an aggregate in
`where`, `group`, `band` or another aggregate `type`.

### Statements

`runs` takes the runs of a project in ascending order of numbers and keeps
those where `where` is true.

Without `group` and without an aggregate in `select` or `order` each run gives a
row. With `group` the runs with equal keys make a row, in order of first
appearance. Values are equal when they are of one kind and equal, and missing equals
missing. With an aggregate and no `group` all runs make one row, also when there are
none. In a row of several runs an expression outside of aggregates is that of
its first run, and missing when there is none.

The columns are the items of `select`. Without `select` they are `id`, `name` and `state` of
each run, the keys and then `count()` as `count` with `group`, and just that
`count` for one row. A column has the name after `as`. Otherwise it is `x` for an item that
is just the plain name `x`, the same without spaces for an item that is just
`param.x`, `tag.x` or `metric.x`, with `.y` or `.y(N)` for a statistic that is written, and `column<i>` for any
other, `i` its position in the list from 1. Two columns with one name are error `duplicate`, after the checks.

`order` sorts the rows stably by its first expression, then the next. In it, a
plain name that is the name of a column stands for that column, before the
fields. Real come before texts and texts before bools, `false` before `true`;
`desc` turns this around. Missing values come last either way. Then `offset` rows are left
out and at most `limit` are kept.

## 7. Comparing Runs

`compare` prints a table with the columns `field` and then `run <n>` for each run
in the order given; two equal runs are error `duplicate`. The rows are
`name`, `state`, `duration`, then `param.<x>` and then `tag.<x>` for each name
that one of the runs has, but only those rows whose values are not all equal
(missing is equal to missing, a number is not equal to a text). Then for each of `metrics`, or for all
that one of the runs has, `metric.<x>`, `metric.<x>.min` and
`metric.<x>.max`. A name in `metrics` that none of them has is error
`no such metric`; one that comes twice is `duplicate`. Parameters are shown as in `show` but texts without quotes,
metrics as reals.

`importance` measures how much each parameter says about a metric. It takes the
runs that `where` keeps, or all, for which the metric's statistic is not
missing. The **target** of a run is that value rounded to a whole number of
millionths: `t * 1e6`, nearest, ties to even, as a 64-bit float. For each
parameter that at least two of these runs have, with at least two different values, use
just the runs that have it, `n` of them:

- The rank of a target is the number of smaller ones plus half of the number of
  equal ones and itself, plus one half. `y` is twice the rank minus `n + 1`, a whole number.
- When all values are numbers, the kind is `rank`. `x` is made from the values
  in the same way. The correlation is `sxy / sqrt(sxx * syy)`, the sums
  of `x * y`, `x * x` and `y * y` as exact integers and then as reals; it is 0 when `syy` is
  0. The score is its absolute value.
- Otherwise the kind is `groups`. For each different value in the order numbers (by size), texts, `false`,
  `true`, `S` is the sum of `y` over its runs and `k` their number. `b` is the
  sum in that order, from 0, of `S * S / k`, with `S * S` an exact integer. The score is
  `sqrt(b / syy)`, and 0 when `syy` is 0.

It prints a table `param,kind,runs,values,score,correlation`: `values` is the number of
different values, `correlation` is missing for `groups`. The rows are in
descending order of `r6(score)`, the score rounded to millionths as the target
is, and then by name.

## 8. Series

`series` prints a table `step,value` of the points of a metric that are not
`nan`, as reals, first smoothed and then thinned out.

- `ema w`: `a = 0`, `z = 1`. For each value `x`: `a = a * w + (1 - w) * x`,
  `z = z * w`, and the result is `a / (1 - z)`.
- `mean k`: the mean of this and up to `k - 1` points before it: the exact sum
  of units as a real divided by their number.
- `median k`: the median of the same points.

`points N` keeps at most `N` points `(x, y)` by *largest triangle, three buckets*.
`x` is the step as a real. With `n <= N` points all stay. Otherwise let
`w = (n - 2) / (N - 2)` as reals, and `edge(i) = floor(i * w) + 1`, at
most `n - 1`. The first point is kept, and `(px, py)` is the point kept last. For `i` from 0 to
`N - 3`: the mean `(cx, cy)` of the points with positions from `edge(i + 1)` to before
`max(edge(i + 2), edge(i + 1) + 1)`: each sum in order from 0, then divided by their
number. Among the positions from `edge(i)` to before `edge(i + 1)` keep the first
one with the largest `abs((px - cx) * (y - py) - (px - x) * (cy - py))`. The last point is kept.

## 9. Charts

`chart` writes an SVG file with one line for each run of the project that `where`
keeps and that has at least one point of the metric that is not `nan`, in
ascending order. The points of a run are smoothed as in section 8.

With `band` the runs are grouped by an expression, as `group` does, and
each group gives one line. Its points are the steps of its runs, ascending; the
value is the mean of the runs that have a point there, added from 0 in order of
the runs, and the lowest and highest of them are the edges of its band.

Each line is thinned to `points`, 200 without it. A band has the edges at the steps that the
line keeps. With `log`, every value of the line and its band becomes `r9(log10(v))` before thinning,
and points where the lowest value is not above 0 are left out first (without `band` the value itself). A line without points is left out.
When no line is left, the statement is error `empty`.

The size is `W` by `H`, 640 by 400 without `size`. The plot goes from `L = 60` to
`R = W - 160` and from `T = 40` to `B = H - 40`, so `size` is large enough. `x0` and `x1` are the smallest and largest step
drawn, and if they are equal 1 is added to `x1`, or 1,024 when they are at least 2^53. `y0` and `y1` are the smallest and largest value drawn
with bands. If they are equal, `y0` goes down and `y1` up by 0.5. Otherwise
`p = (y1 - y0) * 0.05`, and `y0 - p` and `y1 + p` take their place. A point is at
`L + (x - x0) / (x1 - x0) * (R - L)` and `B - (y - y0) / (y1 - y0) * (B - T)`.
A coordinate has at most two digits after the point, in the same way as the text of a real.

**Ticks** of an axis from `a` to `b`: `q = (b - a) / 5`. `s` starts at 1. While
`s * 10 <= q` it is multiplied by 10, then while `s > q` it is divided by 10.
The step `d` is the first of `s`, `s * 2`, `s * 5` and `s * 10` that is at least `q`. The ticks
are `k * d` for the whole numbers `k` from `ceil(a / d)` to `floor(b / d)`. The label is
the text of that real. The y axis with `log` has its ticks at the whole numbers from `ceil(a)`
to `floor(b)` with the label `1e<k>`.

Colours in turn: `#4477aa #ee6677 #228833 #ccbb44 #66ccee #aa3377 #bbbbbb #222255 #225522 #663333`.
A label of a line is `<n> <name>` for a run and the text of the value for a band: a number as a
real, `missing` for a missing one. The title is the metric's name without `title`. In text, `&`, `<`, `>` and `"` are
written as `&amp;`, `&lt;`, `&gt;` and `&quot;`.

The file has these lines, each ended by `\n`. The parts in `<>` are filled in. Coordinates are
separated by a comma, points by a space.

```text
<svg xmlns="http://www.w3.org/2000/svg" width="<W>" height="<H>" viewBox="0 0 <W> <H>" font-family="sans-serif" font-size="11">
<rect width="<W>" height="<H>" fill="#ffffff"/>
<text x="<L>" y="24" font-size="15"><title></text>
```

for each y tick at `y` from the lowest

```text
<line x1="<L>" y1="<y>" x2="<R>" y2="<y>" stroke="#dddddd"/>
<text x="54" y="<y>" text-anchor="end" dominant-baseline="middle"><label></text>
```

for each x tick at `x`, with `B + 4` and `B + 18` filled in

```text
<line x1="<x>" y1="<B>" x2="<x>" y2="<B+4>" stroke="#888888"/>
<text x="<x>" y="<B+18>" text-anchor="middle"><label></text>
```

then the frame

```text
<path d="M<L>,<T>V<B>H<R>" fill="none" stroke="#888888"/>
```

for each line first its band, if it is one: the points of the upper edge from left to right and
then those of the lower edge from right to left

```text
<polygon points="<points>" fill="<colour>" fill-opacity="0.15"/>
```

then the line

```text
<polyline points="<points>" fill="none" stroke="<colour>" stroke-width="1.5"/>
```

then for each of the first 12 lines, `i` from 0, with `yy = T + 8 + 16 * i`, `R + 12`, `R + 28` and `R + 34` filled in

```text
<line x1="<R+12>" y1="<yy>" x2="<R+28>" y2="<yy>" stroke="<colour>" stroke-width="3"/>
<text x="<R+34>" y="<yy>" dominant-baseline="middle"><label></text>
```

then `<text x="<R+12>" y="<T+8+192>">+<n> more</text>` when `n > 0` lines have no label, and at the end `</svg>`.

The statement prints `lines=<n> points=<n> bytes=<n>`: the points of all lines
after thinning and the size of the file.

## 10. Reports, Export And Import

### Report

`report` writes an HTML file. Text in it is escaped as in SVG. The table and chart parts are:

```text
<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title><title></title>
<style>body{font-family:sans-serif;margin:2em}table{border-collapse:collapse}td,th{border:1px solid #ccc;padding:2px 6px;text-align:left}</style>
</head>
<body>
<h1><title></h1>
<p><n> runs: <a> running, <b> finished, <c> failed, <d> killed</p>
<h2>Runs</h2>
```

then the table that `export` gives as CSV, but with at most the first 100 rows. Each table is

```text
<table>
<tr><th><name></th>...</tr>
<tr><td><value></td>...</tr>
</table>
```

with one line for each row. With `by`, `<h2>What matters for <metric></h2>` and the table of
`importance`, with the metric as the name of a column is made. Then for each metric of the project
`<h2><metric></h2>` and the chart of the first 20 runs with the options left out, unless it would be `empty`. At the end
`</body>` and `</html>`. The title is the project's name without `title`. The statement prints
`bytes=<n>`.

### Export

A file name that ends in `.csv` or `.json` chooses the format, any other is error
`type`. It prints `runs=<n> bytes=<n>`. The runs are in ascending order, those that `where` keeps or all.

**CSV** is a table with the columns `id`, `name`, `state`, `parent`, `created`,
`ended`, then `param.<x>`, `tag.<x>` and `metric.<x>` for all names that one of these runs has.
Parameters and the last value of metrics that is not `nan` are written as numbers.

**JSON** has no spaces outside texts. It is `{"project":<name>,"runs":[`, a newline, the runs separated
by a comma and a newline, a newline if there are runs, and `]}` and a newline. A run is

```text
{"name":<text>,"state":<text>,"parent":<p>,"created":<n>,"ended":<n or null>,"params":{...},"tags":{...},"metrics":{"<name>":[[<step>,<value>],...],...}}
```

`p` is the position of the parent among the runs of the file, from 0, or `null`, also when the parent is not in the file. A `nan` is `null`. In texts
`"` and `\` have a `\` in front, `\n`, `\r` and `\t` are written like that, other characters below 32 as `\u00` and two
lowercase hex digits, and all others as they are.

### Import

`import` adds the runs of a file to a project that is there, as one change. It prints `runs=<n> points=<n>`.
The file name decides the format as in `export`, error `type`. Then `io` when it can't be read.

**JSON**: the usual syntax of RFC 8259 in UTF-8, without a byte order mark, at most 64
arrays and objects in each other. Anything else, a key that comes twice in an object
and a `\u` escape for half of a pair is error `syntax`. A number is not looked at before it is used. The value is an object with an array `runs` of objects.
Other keys are ignored everywhere outside of `params`, `tags` and `metrics`. For each run in order and each key in this
order:

- `name`: a text, needed. More than 200 bytes is `range`.
- `state`: one of the four, `finished` if not there.
- `parent`: `null`, not there, or the position of an earlier run in the file. Its state must be `running` if this one's is, else `state`.
- `created`: a whole number, the clock before the statement if not there. `ended`: the same, for a run that is not `running`; it is
  `created` if not there, and `null` counts as not there. Below `created` is error `order`. For a `running` run it must not be there or `null`.
- `params`: an object of numbers, texts and bools. `tags`: an object of texts.
- `metrics`: an object of arrays of points. A point is an array of a step and a number or `null`. Steps that
  don't ascend are error `order`. A metric without points is left out.

What is not as described, also a key in `params`, `tags` or `metrics` that is not a name, is error `type`.
Names are checked before values. A key of these three is looked at in the order of the file. A number is read as in a script with an
optional `-`, and has the same `range` errors and the limit of 10^9; a whole number is digits
alone, else `type`, and is at most 10^18, else `range`.

**CSV**: UTF-8, records ended by `\n` or `\r\n`, the last may lack its ending, empty lines are skipped. Quotes work as in a table; a quote inside an
unquoted field is an ordinary character. Text after a closing quote, an open quote at the end, and a record with
another number of fields than the first are error `syntax`, as are bytes that are not UTF-8 and a file without a record. The first record has the names of the columns:
two equal ones are `duplicate`, no `name` is `type`, and `param.`, `tag.` or `metric.` with something after it that is no name is
`type`, each checked for all columns before the next. Other columns than these, `name` and `state` are ignored. Every further record is a run
without a parent, created and ended at the clock before the statement, and its fields are taken in the order `name`, `state`, then the
others from left to right. An unquoted empty field is missing. A missing name is `type`, one of more than 200 bytes is `range`, a missing state is
`finished`, and `running` or an unknown one is `type`. A parameter
is `true` or `false`, or a number if the whole field is one with an optional `-` (then with its `range` errors), or
else a text; a quoted field is always a text. A tag is a text. A metric is a number or `nan`, else `type`, and gives one point with step 0.

## 11. Sweeps

A sweep has a name of its own, a project, axes and **trials**. A trial has a value for each
axis, a rung from 0, and a run once it is started. Errors of `sweep` in order: the name is
taken, `duplicate`; the names of the axes, in the order written, two are equal or one is `budget`,
`duplicate`; an axis `from` in a `grid`, `type`; `from` is not below `to`, or with `log` not above
0, `range`; with `whole`, one of them is not a whole number, `type`; a grid of more than 100,000 trials,
`range`. The last four are checked axis by axis, but the size of the grid at the end.

- `grid`: every combination, the last axis changing fastest.
- `random`: the numbers `g` come from `g = g * 48271 % 2147483647`, starting from the seed; the
  first one used is the first product. For each trial and each axis in order, one `g`: for `in` it is the literal at
  `g % count`. `whole` is `from + g % (to - from + 1)`. Otherwise `u = g / 2147483647`, and the value is
  `from + u * (to - from)` or with `log` `exp(ln(from) + u * (ln(to) - ln(from)))` as reals, turned into units by
  `v * 1e9` rounded to a whole number, ties to even. With `log` units of more than nine digits are then rounded to nine and zeros
  after them, halves up, which hides the last bits of `exp`. At the end the units are put between `from` and `to`.
- `halving`: the first rung is as `random`.

`sweep` prints `trials=<n>`.

`trial` starts the first trial that has no run, in the sweep's project, with the name `<sweep>-<k>`, `k` its number
from 1. The run gets a parameter for each axis, the tag `sweep` with the sweep's name, and for `halving` the
parameter `budget`, `keep` to the power of the rung. A budget above 10^9 is kept at that. Errors: `done` when all have
runs, then `order`. It prints `run=<n> trial=<k>` and then ` <name>=<value>` for each parameter by name, with texts in quotes.

`advance` starts the next rung of a `halving` sweep: error `type` for others, `done` when the current rung
is `rounds - 1`, `state` when a trial of the rung has no run or one that is `running`. The trials of the
rung are ordered by `r6` of the statistic of their runs, the lowest first or with `highest` the highest first; missing values and
deleted runs are last, and equal ones keep their order. The first `max(n // keep, 1)` of them
give the trials of the new rung, in this order and with the same values. It prints
`rung=<n> kept=<n> best=<k>`, `k` the number of the first one.

`trials` prints a table: `trial`, `rung`, `run`, `state`, and the axes in the order of the sweep. `state` is
that of the run, `deleted`, or `waiting` without one.

Deleting a run leaves its trial.

## 12. The Store

### Files

A **varint** has seven bits a byte, low bits first, the high bit set on all but the last. **Zigzag** maps `v` to
`(v << 1) ^ (v >> 63)`. A **string** is a varint byte length and bytes. CRC-32 is the common one: reflected polynomial `EDB88320`, initial value and final XOR all ones.

| File | Contents |
| --- | --- |
| `catalog.bin` | everything but the points, as it was at the last checkpoint |
| `log.bin` | the changes since |
| `segment-<n>.col` | points; `n` has at least 6 digits, with zeros in front |
| `objects/<aa>/<rest>` | the contents of an artefact; the SHA-256 in lowercase hex is `aa` and the rest |

### Points

Points are stored in chunks of at most 4,096. A **chunk body** is:

1. the number of points, varint, at least 1
2. the first step, varint
3. a byte. 0: all steps have the same distance, and it follows as a varint, 0 for a single point. 1: the `n - 1` distances follow, packed.
4. the number of `nan`s, varint, and for each its position minus the position of the one before minus 1 (the first: its position), varint
5. nothing more when all are `nan`. Otherwise a byte `e`, the largest number up to 9 for which 10^`e` divides the units of all the values that are not `nan`.
   Below, `v` are those units divided by it, `m` of them.
6. a byte for the encoding and the values:

| Code | Layout |
| ---: | --- |
| 0 | the first as a zigzag varint, then the `m - 1` differences from the one before, zigzag, packed |
| 1 | the first as a zigzag varint, then `m - 1` numbers, zigzag, packed: the first difference, and then each difference minus the difference before |
| 2 | for each run of equal values its length as a varint and the value as a zigzag varint |
| 3 | the smallest as a zigzag varint, then all values minus it, packed |

The encoding with the fewest bytes is used, the lowest code on a tie.

**Packed** numbers are cut into blocks of 64, the last may be shorter. A block is a byte with the number of bits `w` of its
largest number, 0 when all are 0, and then the `w` bits of each number after those before it, starting at the lowest bit of
the first byte, padded with zeros to a whole byte.

### Segments

A segment is the 8 bytes `XTSEG001`, chunk bodies, a footer, the footer's length (4), the CRC-32 of the footer (4), and the 8 bytes `XTSEGEND`.
The chunks come by run, then by metric, then by step. The footer is the number of chunks (varint) and for each: run
(varint), metric (string), length (varint), CRC-32 of the body (4), number of points (varint), number of
`nan`s (varint), first and last step (varint), and if a value is not `nan` the first and the last step of such points (varint), then the first, last, smallest and largest units (zigzag varint each) and the sum of
the units (16, signed). Offsets follow from the lengths.

The footer is read and checked when a store is opened, a chunk when its points are needed. Anything wrong in it is error `corrupt`. Chunks of runs that are deleted stay
until `compact`, and are ignored.

### Changes

A **change** is a list of operations. Numbers are varints.

| Code (1) | Then |
| ---: | --- |
| 1 | a new project: name |
| 2 | a new run: number, position of the project from 0, parent or 0, time, name |
| 3 | parameters: run, count, and for each name and value |
| 4 | tags: run, count, and for each name and text |
| 5 | points: run, metric, chunk body |
| 6 | an end: run, state (1 `finished`, 2 `failed`, 3 `killed`), time |
| 7 | an artefact version: run, name, SHA-256 (32), size |
| 8 | a deletion: run |
| 9 | a sweep: name, position of the project, method (1 `grid`, 2 `random`, 3 `halving`), rounds, keep, `highest` 0 or 1, metric, statistic, number of axes, their names, number of trials, and for each its rung and values. Without `halving`, rounds and keep are 0 and metric and statistic empty. |
| 10 | a started trial: position of the sweep, position of the trial, run |
| 11 | a new rung: position of the sweep, count, and the positions of the kept trials in order |
| 12 | the clock: time |

A name or text is a string. A value is 1 and a zigzag varint of units, 2 for `false`, 3 for `true`, or 4 and a string. The statistic is
a string as written after the point, such as `p95` or `at(100)`, and `last` when none is written. The operations of a statement:

- `project` 1, `start` 2, `finish` 6, `delete` 8 for the run named only, `artefact` 7, `sweep` 9, `advance` 11
- `set` 3 or 4 with the names in ascending order. Parameters that do not change are left out, and without any there is no change
- `log` one 5 for each metric in ascending order of names
- `trial` 2, 3, 4 and 10
- `import` for each run 2, 3 if it has parameters, 4 if it has tags, 5 for each metric in ascending order, one for each 4,096 points, and 6 if it has ended

Operations 2 and 6 move the clock to their time when that is later.

### Log

`log.bin` is the 8 bytes `XTLOG001`, the epoch (4), and a record for each change: length (4), CRC-32 (4) and the
operations. A statement's change is handed to the operating system before the statement prints.

### Catalog

`catalog.bin` is the 8 bytes `XTCAT001`, the epoch (4), the length of the body (4), its CRC-32 (4) and the body: the number of the next run,
the number of the next segment, how many segments are in use and their numbers in ascending order, and then operations that make
everything else: 1 for each project, for each run in ascending order 2, 3 and 4 if there are any, 7 for each artefact by name and then version,
and 6 if it has ended; for each sweep 9 with all its trials, and 10 for each that has a run; and at the end 12.

### Statements

- `checkpoint` writes the points that are not in a segment to a new one with the next number, if there are any,
  then a catalog with the epoch one higher under the name `catalog.tmp`, which is synced and renamed, and then an empty log with that
  epoch. It prints `epoch=<n> points=<n> bytes=<n>`, the points and size of the new segment.
- `compact` does the same with all points of all runs, cut again into chunks of 4,096, so that one segment is in use, or none without points. Then
  it removes the files of the old ones.
- `gc` removes each file in `objects` that no artefact has, and segment files that are not in use, and prints
  `objects=<n> segments=<n> bytes=<n>`, what it removed. Empty directories stay.
- `reopen` opens the store again and prints `records=<n> dropped=<n>`.
- `tear n` cuts the last `n` bytes of the log, or all, `damage` turns over all bits of one byte of a file in `<dir>`, counted from 0,
  error `io` when it is not there. Both print `ok` and change only the file. They are for tests, and the store must be opened again before
  any statement but these.

### Opening

Without a catalog the epoch is 0, and there is nothing. The segments in use must be there. A log
that is missing, shorter than its 12 bytes or of an epoch below the catalog's is replaced by an empty one with the catalog's epoch. One with a higher
epoch or another beginning is `corrupt`. Its records are done in order up to the first that is cut short, has a
length of 0 or a wrong CRC-32. `dropped` is the number of bytes from there, and the file is cut there. `records` is the number that were
done. A record with a right CRC-32 that can't be done is `corrupt`: it does not have the
format above, names something that is not there, makes a project, sweep or run number that is there already, or has steps that do not ascend. The same goes for the
operations of a catalog.

After a `reopen` that fails, every statement but `reopen`, `tear` and `damage` is error `closed`, once it is
read without errors.

## 13. Benchmark

`rng()` is `g = g * 48271 % 2147483647`, starting from 2718, and gives the new `g`. `n` is the number of runs. Remove `<dir>/store` first. Statements are run as a script
would, and their output is hashed. `//` is division of integers that are not negative.

1. Run `project vision; project language;` and
   `sweep tune on vision random <n> seed 4242 over lr from 1e-5 to 1e-1 log, layers from 2 to 12 whole, dropout from 0 to 0.5, optimizer in ("adam", "sgd", "lion"), warmup in (true, false);`
2. For `i` from 0 to `n - 1`, `r = rng()`: run `trial tune at <1700000000 + 100 * i>;` and
   `set <run> tag team = "<T>", host = "node <r // 4 % 16>";` with `T` from `[red, blue, green, gold]` at `r % 4`. When `i % 10 == 9` also
   `start vision "eval <i>" in <run>; set <child> param split = "<S>"; log <child> step 0 accuracy = 0.<r // 64 % 900 + 100>; finish <child>;`, `S` being `test` when `r % 3 == 0`, else `dev`.
   Then log the points of the run:
   - `steps = 400 + r // 64 % 1200`, `rate` is the units of `lr`, and `l` the value of `layers`
   - `speed = 1 + rate // 1000000 + 2 * l`, `floor = 800 + 40 * (12 - l) + dropout // 1000000`, with the units of `dropout`
   - for each `k` from 0 to `steps - 1`, `s = rng()`:
     `base = 20000 * 200 // (200 + k * speed)`;
     `loss = (floor + base + s % 201) * 100000`;
     `accuracy = (9900 - (floor + base) * 9000 // 26000 - s // 201 % 91) * 100000`;
     `grad_norm = (s // 1000 % 100000 + base) * 1000`;
     `epoch = k // 100 * 1000000000`;
     `learning_rate` is `rate * (k + 1) // 100` for `k < 100`, then `rate` for `k < steps // 2`, and then `rate // 2`.
     These are units. Points with `k % 5 == 0` have `epoch` and `learning_rate`, all have the others. When `rate > 30000000` and `k > steps - 20`, `loss` is `nan`.
   - Every 50 steps, and at the end, the points since are one change with one operation for each metric in ascending order.
   - The run ends with `finish <run> at <1700000000 + 100 * i + 60>;`, or `finish <run> failed at` the same when its `loss` had a `nan`.

   After the run with `i == n // 2`, run `checkpoint;`.
3. Store artefacts: for every run of the sweep with `i % 4 == 0` a file `model.txt` in `<dir>` with the text `model <i % 24>\n` repeated `2000 + i % 24` times, and `artefact <run> "model" from "model.txt"; artefact <run> "notes" text "seen <i>";`.
4. Run `checkpoint;` `reopen;` and then, with `m` the first number of `7 * n // 10` and `1`, that is the larger:

   ```text
   runs vision where metric.loss.min < 0.2 and tag.team != "gold" select id, name, param.lr, metric.loss.min, metric.loss.std, metric.loss.tail(50) order metric.loss.tail(50), id limit 20;
   runs vision where depth == 0 group param.optimizer, param.warmup select param.optimizer, param.warmup, count() as runs, mean(metric.accuracy.max) as top, median(metric.loss.median) as middle, std(metric.loss.last) as spread order top desc;
   runs vision where name ~ "tune-*7" and not (state == "failed" or param.dropout > 0.4) select id, name, metric.grad_norm.p95 as heavy, metric.loss.slope * 1000 as slope, metric.accuracy.area / metric.accuracy.last_step as level order heavy desc limit 15;
   runs vision group tag.host select tag.host as host, count(metric.loss) as runs, min(metric.loss.min) as best, max(metric.accuracy.at(300)) as early order best, host;
   runs vision where parent is not missing group param.split select param.split, count() as runs, mean(metric.accuracy) as score order param.split;
   count vision where state == "failed" and log10(param.lr) > -1.6;
   importance vision of metric.loss.min;
   importance vision of metric.accuracy.tail(20) where depth == 0 and state == "finished";
   compare 1, 2, 3, <m>;
   series 1 loss smooth ema 0.95 points 60;
   series 2 grad_norm smooth median 9 points 40;
   series <m> accuracy smooth mean 25 points 50;
   chart vision metric loss to "loss.svg" where tag.host == "node 5" smooth ema 0.9 points 150 log;
   chart vision metric accuracy to "accuracy.svg" band param.optimizer smooth mean 20 size 900 500 title "Accuracy by optimizer";
   ```
5. Run
   `sweep halve on language halving 27 seed 99 rounds 3 keep 3 by metric.score.max highest over width in (64, 128, 256), scale from 0.1 to 2;`
   and for each rung from 0 to 2: for each trial of the rung `trial halve;` and, for `k` from 0 to `9 * budget - 1`, `log <run> step <k> score = <V>;` with `V` the number
   with the units `(width * 1000 + rng() % 50000) * (k + 1) // (k + 3) * 1000`, and `finish <run>;`. Then `advance halve;`, also after the last, and at the end `trials halve;`.
6. Run `export vision to "vision.json" where id <= <n // 10 + 5>; import "vision.json" into language; export language to "language.csv"; import "language.csv" into language;` and
   `delete <m>;` and `delete 1;`, then `tear 5; reopen; compact; gc; checkpoint; status;`,
   `report vision to "report.html" title "Vision" by metric.loss.min;` and
   `runs language group state select state, count() as runs, mean(metric.accuracy.mean) as accuracy, sum(metric.epoch.count) as epochs order state;`

The result line is

```text
experiment_tracker runs=<n> points=<n> stored=<n> files=<n> checksum=<n>
```

`runs` and `points` are what `status` counts, `stored` is the size of the segments in use then. `files` is the CRC-32 of `loss.svg`, `accuracy.svg`, `vision.json`,
`language.csv`, `report.html` and the segment in use, in a row. `checksum` is the 64-bit FNV-1a hash of all that was printed: start from
14695981039346656037, and for each byte XOR it in and multiply by 1099511628211, wrapping. Both are written in decimal.

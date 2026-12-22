# Refactoring with tests and better errors

`logscan` works, and it is the kind of program that tends to stay in one file
long after it should have been split up. The trouble with one file is not its
length. It is that every part can reach every other part, so nothing can be
checked on its own. To find out whether `parse_line` handles a lowercase level,
we would have to write a log file, run the whole program, and read the report.

In this section we'll make five changes, in an order that keeps the program
working after each one:

1. Split `main.au` into modules, one per job.
2. Give `parse_line` an error type that says why a line was rejected.
3. Move argument handling into a `Config` value, and add a `--min-level`
   option.
4. Write tests for each module, and use one of them to drive a fix.
5. Run `aura verify` on each module, to prove what the tests only sampled.

Along the way we'll replace the raw `io.Error.NotFound` messages with ones a
person can act on.

## Deciding where the lines go

A useful test for where a module boundary belongs is to ask what each part of
the program needs to know. The parser needs to know the log format and nothing
about counting. The counting code needs records, but not where they came from.
The report needs a summary, but not the format of the input. Argument handling
needs to know the command-line syntax and nothing else. And `main` is the only
part that should know about all of them, because its job is to connect them.

That gives us five files:

```text
logscan/
├── Aura.toml
├── app.log
├── src/
│   ├── config.au    command-line arguments into a Config
│   ├── main.au      run, error messages, exit statuses
│   ├── records.au   Level, Record, and parse_line
│   ├── report.au    a Summary into report text
│   └── stats.au     records into a Summary
└── tests/
```

A file under `src/` is a module named after its path, so `src/records.au` is
the module `records`, imported with `import records` or
`from records import Record`. [Chapter 7](/book/ch07-00-modules-and-packages)
covered the rules. The only one we need right now is that everything in a
module is private unless it is marked `public`.

## The records module

Let's move the parsing code first, since everything else depends on it. Create
`src/records.au` and move `Level`, `Record`, `parse_level`, `parse_line`, and
`level_name` into it, with `public` on each declaration other modules will
use. While we're here, we'll make the change the end of the last section asked
for: instead of returning `None` for a bad line, `parse_line` will say what was
wrong with it.

*Filename: src/records.au*

```aura
public enum Level:
    Debug
    Info
    Warn
    Error

public class Record:
    public timestamp: str
    public level: Level
    public service: str
    public message: str

public enum ParseError:
    TooFewFields(found: int64)
    UnknownLevel(text: str)

public def parse_level(text: str) -> Level | None:
    ensures (result is None) == (text not in ["DEBUG", "INFO", "WARN", "ERROR"])
    match text:
        case "DEBUG":
            return Level.Debug
        case "INFO":
            return Level.Info
        case "WARN":
            return Level.Warn
        case "ERROR":
            return Level.Error
        case _:
            return None

public def level_name(level: Level) -> str:
    ensures 4 <= len(result) and len(result) <= 5
    match level:
        case Level.Debug:
            return "DEBUG"
        case Level.Info:
            return "INFO"
        case Level.Warn:
            return "WARN"
        case Level.Error:
            return "ERROR"

public def parse_line(line: str) -> Result[Record, ParseError]:
    ensures match result:
        case Err(ParseError.TooFewFields(found)): 0 <= found and found < 4
        case _: true
    fields = line.split_whitespace()
    if fields.len() < 4:
        return Err(ParseError.TooFewFields(found=fields.len()))
    level = parse_level(fields[1])
    if level is None:
        return Err(ParseError.UnknownLevel(text=fields[1].clone()))
    return Ok(Record(
        timestamp=fields[0].clone(),
        level=level,
        service=fields[2].clone(),
        message=" ".join(fields[3:]),
    ))

public def describe(error: ParseError) -> str:
    ensures len(result) > 0
    match error:
        case ParseError.TooFewFields(found):
            return f"expected at least 4 fields, found {found}"
        case ParseError.UnknownLevel(text):
            return f"unknown level `{text}`"
```

<span class="caption">Listing 12-14: The parser in its own module, with a reason for every rejected line</span>

`parse_line` now returns `Result[Record, ParseError]` instead of
`Record | None`. The question to ask when choosing between them is whether the
caller could do anything useful with a reason. In the last section the answer
was no; now we want to print one, so the absence carries data. Each variant of
`ParseError` holds exactly what the message needs: the number of fields found,
or the word that wasn't a level. Keeping the reason as an enum, rather than
building the message string inside `parse_line`, means a test can check *which*
failure happened without comparing English sentences, and the wording lives in
one place, `describe`.

Each public function now also states a contract, because other modules will
call it and, as [Chapter 11](/book/ch11-04-contracts-and-proofs#proofs-and-run-time-checks)
explained, a caller in another module is verified against the contract alone.
`parse_level` promises that it returns `None` exactly when the word isn't one
of the four level names. `level_name` promises a name of four or five letters,
which the report's columns rely on. `describe` never returns an empty message.
And `parse_line`'s `ensures` uses a `match` on the result to say what a
`TooFewFields` error carries: a count of fields below 4. The `case _: true` arm
says there is nothing to promise about the other outcomes.

Notice the `public` on each field of `Record` as well as on the class. Marking
a class public lets other modules name it, but its fields stay private unless
they are marked too. If you leave the fields private, the first module that
reads one will tell you:

```console
$ aura check src/main.au
error[AU2999]: field `level` is private on `Record`
 --> src/stats.au:59:32
   |
59 |                 if rank(record.level) >= rank(min_level):
   |                                ^
```

That default is deliberate. A field you haven't made public is one you can
rename or remove without breaking another module, so Aura makes you opt in to
each one. For a plain data type like `Record`, whose whole purpose is to carry
these four values, public fields are the right choice.

## The stats module

`Summary`, `bump`, and `summarize` move to `src/stats.au`. Two things change.
A skipped line now records its reason alongside its number, so we give it a
small class, `Skipped`. And `summarize` takes a minimum level, so that
`--min-level warn` can drop `DEBUG` and `INFO` records. Comparing levels needs
an order, which `rank` provides.

*Filename: src/stats.au*

```aura fragment
import records
from records import Level

public class Skipped:
    public line: int64
    public reason: str

public class Summary:
    public total: int64
    public skipped: list[Skipped]
    public by_level: dict[Level, int64]
    public by_service: dict[str, int64]
    public errors_by_service: dict[str, int64]

    @trusted("counts go up by one per log line, so they stay far below the int64 limit")
    public def add(mut self, record: records.Record):
        ensures self.total == old(self.total) + 1
        self.total += 1
        bump(self.by_level, record.level)
        bump(self.by_service, record.service.clone())
        if record.level == Level.Error:
            bump(self.errors_by_service, record.service.clone())

@trusted("counts go up by one per log line, so they stay far below the int64 limit")
def bump[K](counts: mut dict[K, int64], key: own K):
    match counts.get(key):
        case Lookup.Found(count):
            counts[key] = count + 1
        case Lookup.Missing:
            counts[key] = 1

public def rank(level: Level) -> int32:
    ensures 0 <= result and result <= 3
    match level:
        case Level.Debug:
            return 0
        case Level.Info:
            return 1
        case Level.Warn:
            return 2
        case Level.Error:
            return 3

@trusted("line numbers and counts go up by one per line, so they stay far below the int64 limit")
public def summarize(text: str, min_level: Level) -> Summary:
    ensures 0 <= result.total and result.total <= len(text)
    mut summary = Summary(
        total=0,
        skipped=[],
        by_level={},
        by_service={},
        errors_by_service={},
    )
    for number, line in enumerate(text.lines(), start=1):
        if line.trim() == "":
            continue
        match records.parse_line(line):
            case Ok(record):
                if rank(record.level) >= rank(min_level):
                    summary.add(record)
            case Err(error):
                summary.skipped.append(Skipped(line=number, reason=records.describe(error)))
    return summary
```

<span class="caption">Listing 12-15: Counting, in its own module, with a level filter</span>

`rank` states its promise as a contract: the `ensures` line says every level
maps to a number from 0 to 3. It costs one line, it tells a reader the range
without reading the `match`, and later in this section `aura verify` will
prove it.

The other two public functions, `add` and `summarize`, kept their `@trusted`
lines from the last section, and as public functions they now promise
something too. `add` promises that it counted exactly one more record, using
`old` from [Chapter 11](/book/ch11-06-proving-types#what-a-method-changed-old).
`summarize` promises a total no larger than the text is long, which is true
because every record takes up at least a few characters of its line. A
trusted function's body isn't proved, but its contract is still checked
while the program runs, and callers rely on it.

`bump` has no `public`, so it stays an implementation detail of `stats`. No
other module can call it, which means we can change how counting works later
without looking anywhere else.

This module uses both import forms: `import records` for the functions and for
`Record`, which it names as `records.Record`, and `from records import Level`
for the type it uses everywhere. Which form to use is mostly a matter of
taste: `records.Record` tells a reader at the point of use where the type comes
from, while `Level` reads better in the many places that compare levels.

## The report module

In the single-file version, `print_report` printed as it went. That is fine
for a program and awkward for a test, because a test has no easy way to look
at what was printed. So `report.render` builds the lines in a list and returns them
joined into one string, and `main` does the printing. The report now also
lists each skipped line with its reason, and leaves out the errors block when
there were no errors.

*Filename: src/report.au*

```aura fragment
from records import Level, level_name
from stats import Summary

public def render(path: str, summary: Summary) -> str:
    ensures len(result) > 0
    mut out: list[str] = []
    out.append(f"{path}: {summary.total} records, {summary.skipped.len()} skipped")
    out.append("")
    out.append("by level")
    for level in [Level.Debug, Level.Info, Level.Warn, Level.Error]:
        match summary.by_level.get(level):
            case Lookup.Found(count):
                out.append(row(level_name(level), count))
            case Lookup.Missing:
                pass
    out.append("")
    out.append("by service")
    for service in sorted(summary.by_service.keys()):
        out.append(row(service, summary.by_service[service]))
    if summary.errors_by_service.len() > 0:
        out.append("")
        out.append("errors by service")
        for service in sorted(summary.errors_by_service.keys()):
            out.append(row(service, summary.errors_by_service[service]))
    if summary.skipped.len() > 0:
        out.append("")
    for skipped in summary.skipped:
        out.append(f"skipped line {skipped.line}: {skipped.reason}")
    return "\n".join(out)

def row(name: str, count: int64) -> str:
    return f"  {name:<8s}{count:>5d}"
```

<span class="caption">Listing 12-16: The report as a function from a summary to text</span>

The repeated format string became the private helper `row`, so the column
widths are written once. Separating "compute the text" from "write the text"
is worth doing in almost any program that produces output. It is what lets the
test at the end of this section check the report without capturing standard
output.

## Arguments as a Config

So far `main` has looked at `args[0]` directly. With an option to support, the
argument handling grows enough to deserve its own module and its own error
type. The goal is that every mistake a user can make on the command line turns
into a specific message, and none of them turns into a trap.

*Filename: src/config.au*

```aura fragment
from records import Level, parse_level

public class Config:
    public path: str
    public min_level: Level

public enum ConfigError:
    MissingPath
    MissingValue(flag: str)
    UnknownFlag(flag: str)
    BadLevel(text: str)
    ExtraArgument(text: str)

public def parse_args(args: list[str]) -> Result[Config, ConfigError]:
    ensures match result:
        case Ok(settings): settings.path in args
        case Err(_): true
    mut path: str | None = None
    mut min_level = Level.Debug
    mut index = 0
    while index < args.len():
        invariant path is None or path in args
        arg = args[index].clone()
        if arg == "--min-level":
            if index + 1 >= args.len():
                return Err(ConfigError.MissingValue(flag=arg))
            text = args[index + 1].clone()
            match parse_level(text):
                case Level as level:
                    min_level = level
                case None:
                    return Err(ConfigError.BadLevel(text=text))
            index += 2
        elif arg.starts_with("-"):
            return Err(ConfigError.UnknownFlag(flag=arg))
        elif path is not None:
            return Err(ConfigError.ExtraArgument(text=arg))
        else:
            path = arg
            index += 1
    match own path:
        case str as found:
            return Ok(Config(path=found, min_level=min_level))
        case None:
            return Err(ConfigError.MissingPath)

public def describe(error: ConfigError) -> str:
    ensures len(result) > 0
    match error:
        case ConfigError.MissingPath:
            return "missing the log file to read"
        case ConfigError.MissingValue(flag):
            return f"`{flag}` needs a value"
        case ConfigError.UnknownFlag(flag):
            return f"unknown option `{flag}`"
        case ConfigError.BadLevel(text):
            return f"`{text}` is not a level; use debug, info, warn, or error"
        case ConfigError.ExtraArgument(text):
            return f"unexpected argument `{text}`; logscan reads one file"
```

<span class="caption">Listing 12-17: Parsing the command line into a `Config`, or a specific error</span>

`parse_args` takes the argument list as a parameter instead of calling
`sys.args()` itself. That one decision is what makes it testable: a test can
pass `["app.log", "--min-level", "warn"]` without starting a process.

The loop walks the arguments with an explicit index, because `--min-level`
consumes two of them. Each argument is cloned into an owned `arg`, since most
paths through the loop store it somewhere: in `path`, or in an error variant
that outlives the list. Every check that could go wrong returns a
`ConfigError` naming the exact argument at fault. A path is `str | None` until
we find one, and the final `match own` turns it into a `Config` or a
`MissingPath` error. `own` moves the string out of `path` into `found`, so the
`Config` takes it over without a copy.

The contract of `parse_args` promises that the path in a `Config` is one of
the arguments it was given, never a string it made up. The loop carries that
fact in an `invariant`: whenever `path` holds a string, the string is in
`args`.

The flag names a minimum level, and it reuses `parse_level` from the records
module. That reuse is a small win of the module split: the set of valid levels
is defined in one place, and the log parser and the command line can't drift
apart.

## A thin main

What's left for `main.au` is the glue: parse the arguments, run, and turn
each failure into a message and an exit status.

*Filename: src/main.au*

```aura fragment
import config
import fs
import io
import report
import stats
import sys

def run(settings: config.Config) -> Result[None, io.Error]:
    text = try fs.read_to_string(settings.path)
    summary = stats.summarize(text, settings.min_level)
    print(report.render(settings.path, summary))
    return Ok(None)

def explain(error: io.Error) -> str:
    match error:
        case io.Error.NotFound:
            return "no such file"
        case io.Error.PermissionDenied:
            return "permission denied"
        case io.Error.IsDirectory:
            return "it is a directory, not a file"
        case io.Error.InvalidData:
            return "the file is not valid UTF-8 text"
        case _:
            return f"{error}"

def main() -> int32:
    match config.parse_args(sys.args()):
        case Ok(settings):
            match run(settings):
                case Ok(_):
                    return 0
                case Err(error):
                    eprint(f"logscan: cannot read {settings.path}: {explain(error)}")
                    return 1
        case Err(error):
            eprint(f"logscan: {config.describe(error)}")
            eprint("usage: logscan <path> [--min-level LEVEL]")
            return 2
```

<span class="caption">Listing 12-18: `main.au` reduced to wiring and error messages</span>

`explain` translates the `io.Error` variants a user is likely to cause into
plain words, and falls back to the variant's own rendering for the rest.
`InvalidData` is what `fs.read_to_string` reports when a file isn't valid
UTF-8, which is worth a clear message, since pointing a text tool at a binary
file by mistake is common. We kept the `io.Error` value all the way up to this
function instead of turning it into a string inside `run`. That way the
decision about wording is made once, at the top, where we know who is reading.

Usage errors exit with 2 and print the usage line. A file that can't be read
exits with 1 and doesn't, because the usage was fine. Here is every failure we
know how to cause:

```console
$ aura run src/main.au --
logscan: missing the log file to read
usage: logscan <path> [--min-level LEVEL]
$ aura run src/main.au -- --verbose app.log
logscan: unknown option `--verbose`
usage: logscan <path> [--min-level LEVEL]
$ aura run src/main.au -- app.log --min-level
logscan: `--min-level` needs a value
usage: logscan <path> [--min-level LEVEL]
$ aura run src/main.au -- app.log --min-level loud
logscan: `loud` is not a level; use debug, info, warn, or error
usage: logscan <path> [--min-level LEVEL]
$ aura run src/main.au -- app.log other.log
logscan: unexpected argument `other.log`; logscan reads one file
usage: logscan <path> [--min-level LEVEL]
$ aura run src/main.au -- nope.log
logscan: cannot read nope.log: no such file
$ aura run src/main.au -- src
logscan: cannot read src: it is a directory, not a file
```

Compare these with the first section's `io.Error.NotFound`. Each message now
names the thing that was wrong and, where it helps, what would be right.

## Testing each module

`aura new` created a `tests/` directory with a placeholder in it. Delete
`tests/smoke.au`; we'll replace it with one test file per module. As
[Chapter 11](/book/ch11-00-testing) explained, `aura test` runs every
parameterless function whose name starts with `test_` in the files under
`tests/`, and a test fails when it traps, for example on a failed `assert`.
Test files import the package's modules the same way `main.au` does.

Start with the parser. A test for a good line checks the fields, and a test
for a bad line checks which `ParseError` came back:

*Filename: tests/test_records.au*

```aura fragment
from records import Level, ParseError, parse_line

def test_parses_a_well_formed_line():
    match parse_line("2026-10-31T09:14:09 ERROR db connection reset by peer"):
        case Ok(record):
            assert record.level == Level.Error
            assert record.service == "db"
            assert record.message == "connection reset by peer"
        case Err(error):
            assert false, f"unexpected error {error}"

def test_short_line_reports_field_count():
    match parse_line("connection pool exhausted"):
        case Ok(_):
            assert false, "a three-field line should not parse"
        case Err(error):
            assert error == ParseError.TooFewFields(found=3)
```

<span class="caption">Listing 12-19: Tests for `parse_line`</span>

Because `ParseError` is an enum with data, the second test compares the whole
value, `TooFewFields(found=3)`, which checks both the kind of failure and the
count it carries.

For `stats`, a small log written inline as a string is enough. It has a good
`INFO` line, a blank line, a good `ERROR` line, and a bad one:

*Filename: tests/test_stats.au*

```aura fragment
from records import Level
from stats import summarize

LOG = "2026-10-31T09:00:00 INFO api up\n\n2026-10-31T09:00:01 ERROR api down\ngarbage\n"

def test_counts_records_and_skips_bad_lines():
    summary = summarize(LOG, Level.Debug)
    assert summary.total == 2
    assert summary.skipped.len() == 1
    assert summary.skipped[0].line == 4
    assert summary.by_service["api"] == 2
    assert summary.errors_by_service["api"] == 1

def test_min_level_filters_records():
    summary = summarize(LOG, Level.Error)
    assert summary.total == 1
    assert summary.by_level.len() == 1
```

<span class="caption">Listing 12-20: Tests for `summarize`</span>

The first test pins down two decisions we made on purpose: the blank line is
not counted as skipped, and the skipped line is reported as line 4, counting
from 1. Those are exactly the details a later edit could break without anyone
noticing, so they are the details worth testing.

It's good practice to see a test fail once, to know that it can. Change
`summary.total == 2` to `== 3` and run only this file:

```console
$ aura test tests/test_stats.au
FAILED tests/test_stats.au::test_counts_records_and_skips_bad_lines
error[AU4001]: assertion failed
 --> tests/test_stats.au:8:5
  |
8 |     assert summary.total == 3
  |     ^
  = note: left = 2
  = note: right = 3
  = note: Aura call chain (innermost first): test_counts_records_and_skips_bad_lines at 6:1
ok tests/test_stats.au::test_min_level_filters_records
1 passed; 1 failed
```

For a comparison, the failure shows both operands, so you can see what the
code produced without adding a `print`. Put the 2 back.

The report test uses `summarize` to build its input and checks two lines of
the output:

*Filename: tests/test_report.au*

```aura fragment
from records import Level
from report import render
from stats import summarize

def test_report_lists_skipped_lines_with_reasons():
    summary = summarize("2026-10-31T09:00:00 INFO api up\nshort line\n", Level.Debug)
    text = render("test.log", summary)
    assert text.starts_with("test.log: 1 records, 1 skipped")
    assert text.contains("skipped line 2: expected at least 4 fields, found 2")
```

And the configuration tests try a good command line, the default, and two
mistakes:

*Filename: tests/test_config.au*

```aura fragment
from config import ConfigError, parse_args
from records import Level

def test_path_and_level():
    match parse_args(["app.log", "--min-level", "warn"]):
        case Ok(settings):
            assert settings.path == "app.log"
            assert settings.min_level == Level.Warn
        case Err(error):
            assert false, f"unexpected error {error}"

def test_level_defaults_to_debug():
    match parse_args(["app.log"]):
        case Ok(settings):
            assert settings.min_level == Level.Debug
        case Err(error):
            assert false, f"unexpected error {error}"

def test_rejects_unknown_flag():
    match parse_args(["--verbose", "app.log"]):
        case Ok(_):
            assert false, "--verbose should be rejected"
        case Err(error):
            assert error == ConfigError.UnknownFlag(flag="--verbose")

def test_missing_path():
    match parse_args([]):
        case Ok(_):
            assert false, "no arguments should be rejected"
        case Err(error):
            assert error == ConfigError.MissingPath
```

<span class="caption">Listing 12-21: Tests for `parse_args`</span>

## Letting a test find a bug

We wrote `test_path_and_level` the way a user would type the command, with a
lowercase `warn`, and that is a problem: `parse_level` only knows the
upper-case spellings. Logs from some other services spell levels in lower case
too, so let's state that requirement as a test in `tests/test_records.au`
before we fix anything:

```aura fragment
def test_level_is_case_insensitive():
    match parse_line("2026-10-31T09:20:00 warn api retrying upstream"):
        case Ok(record):
            assert record.level == Level.Warn
        case Err(error):
            assert false, f"unexpected error {error}"
```

Now run the whole suite:

```console
$ aura test
FAILED tests/test_config.au::test_path_and_level
error[AU4001]: unexpected error config.ConfigError.BadLevel(warn)
 --> tests/test_config.au:10:13
   |
10 |             assert false, f"unexpected error {error}"
   |             ^
  = note: Aura call chain (innermost first): test_path_and_level at 4:1
ok tests/test_config.au::test_level_defaults_to_debug
ok tests/test_config.au::test_rejects_unknown_flag
ok tests/test_config.au::test_missing_path
ok tests/test_records.au::test_parses_a_well_formed_line
ok tests/test_records.au::test_short_line_reports_field_count
FAILED tests/test_records.au::test_level_is_case_insensitive
error[AU4001]: unexpected error records.ParseError.UnknownLevel(warn)
 --> tests/test_records.au:24:13
   |
24 |             assert false, f"unexpected error {error}"
   |             ^
  = note: Aura call chain (innermost first): test_level_is_case_insensitive at 19:1
ok tests/test_report.au::test_report_lists_skipped_lines_with_reasons
ok tests/test_stats.au::test_counts_records_and_skips_bad_lines
ok tests/test_stats.au::test_min_level_filters_records
8 passed; 2 failed
```

Two failures with one cause, and the messages from our `assert false, ...`
lines say what the cause is: `warn` was rejected as a level, once on the
command line and once in a log line. This is where the `ParseError` and
`ConfigError` enums earn their keep in tests, too. The failure shows the exact
variant and its payload, not a bare "parse failed".

The fix belongs in one place, `parse_level`: match on the upper-cased text,
and say the same in its contract:

```aura fragment
public def parse_level(text: str) -> Level | None:
    ensures (result is None) == (text.to_upper() not in ["DEBUG", "INFO", "WARN", "ERROR"])
    match text.to_upper():
        case "DEBUG":
            return Level.Debug
```

`to_upper()` returns a new string, and the `match` compares that against the
literal cases. If we changed only the `match`, the old `ensures` would be
wrong, since `"warn"` now gives a level, and `aura test` would stop before
running anything because the clause is not proved. Run the tests again:

```console
$ aura test
ok tests/test_config.au::test_path_and_level
ok tests/test_config.au::test_level_defaults_to_debug
ok tests/test_config.au::test_rejects_unknown_flag
ok tests/test_config.au::test_missing_path
ok tests/test_records.au::test_parses_a_well_formed_line
ok tests/test_records.au::test_short_line_reports_field_count
ok tests/test_records.au::test_level_is_case_insensitive
ok tests/test_report.au::test_report_lists_skipped_lines_with_reasons
ok tests/test_stats.au::test_counts_records_and_skips_bad_lines
ok tests/test_stats.au::test_min_level_filters_records
10 passed; 0 failed
```

Both tests pass, because the command line and the parser share
`parse_level`. When you are working on one module, `-k` narrows the run to
test names containing a substring. Use the file name, since a word like
`records` also appears in some test names in `test_stats.au`:

```console
$ aura test -k test_records.au
ok tests/test_records.au::test_parses_a_well_formed_line
ok tests/test_records.au::test_short_line_reports_field_count
ok tests/test_records.au::test_level_is_case_insensitive
3 passed; 0 failed
```

## Proving what the tests sampled

Ten tests pass, and each one checks a line of input we thought of. Every
`aura test` and `aura run` has also been proving the code it was about to run,
because at the `strict` level a command doesn't start while a check is
unproved. Before we call the refactoring done, let's look at
what those proofs say, with the question from
[Chapter 11](/book/ch11-04-contracts-and-proofs): which of the checks
in this code, the implicit ones included, can never fail, for any input?
Given a file, `aura verify` proves that file against the contracts of what
it imports, so we can go one module at a time. Start with the one that
handles the most hostile input, the command line:

```console
$ aura verify src/config.au
verified src/config.au: 10 of 10 checks proved in 2 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
```

Besides the `ensures` and the `invariant` we wrote, the verifier found
checks of its own to prove, among them that each `args[...]` read is inside
the list and that no addition to `index` overflows. All ten hold for every
argument list anyone could type. That is a stronger statement than the tests
make, and it is the goal we set for this module, that no command line turns
into a trap, now with a proof behind it.

To see what the proof rests on, delete the two lines of `parse_args` that
handle a flag with no value:

```aura fragment
            if index + 1 >= args.len():
                return Err(ConfigError.MissingValue(flag=arg))
```

Run the tests and all ten still pass, because none of them ends a command
line with `--min-level`. The verifier doesn't need one that does:

```console
$ aura verify src/config.au
error[AU5101]: cannot prove list index in range
 --> src/config.au:25:25
   |
25 |             text = args[index + 1].clone()
   |                         ^
  = note: in `parse_args` (index in range check)
  = note: counterexample: len(args) = 5928
error[AU5101]: cannot prove integer result in range
 --> src/config.au:31:13
   |
31 |             index += 2
   |             ^
  = note: in `parse_args` (overflow check)
  = note: counterexample: len(args) = 9223372036854775807
verified src/config.au: 7 of 9 checks proved in 2 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
```

The first error is the missing test, written for us. The counterexample
shows only the length of the list, so read it together with the line: some
`--min-level` sits at the end of the arguments, and `args[index + 1]` reads
past it. The shortest such list is `logscan --min-level`. The guard we
deleted was the only thing between that command and an out-of-range read.
Put the two lines back.

The parser is in the same shape:

```console
$ aura verify src/records.au
verified src/records.au: 9 of 9 checks proved in 4 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
```

Four of the nine are the promises in the four contracts. The rest come from
`parse_line`, chiefly the reads of `fields[0]`, `fields[1]` (twice), and
`fields[2]`. The verifier knows nothing about the words `split_whitespace`
returns, and that turns out not to matter: the early return for
`fields.len() < 4` means every later index is in range. A log line can
hold anything, and `parse_line` cannot trap on it.

`stats.au` is where we wrote the `@trusted` lines, and they are where the
proofs stop:

```console
$ aura verify src/stats.au
verified src/stats.au: 1 of 1 checks proved in 6 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
```

The one proved check is `rank`'s `ensures`. The three trusted functions
contribute none, because a trusted body isn't proved. To see what the
`@trusted` lines stand in for, delete all three and verify again:

```console
$ aura verify src/stats.au
error[AU5101]: cannot prove `ensures` clause `self.total == old(self.total) + 1`
 --> src/stats.au:16:22
   |
16 |         ensures self.total == old(self.total) + 1
   |                      ^
  = note: in `Summary.add` (ensures check)
  = note: counterexample: self.total = 9223372036854775807, len(self.skipped) = 0, len(self.by_service) = 1, len(self.errors_by_service) = 1, record.timestamp = "", variant of record.level = Error, record.service = "", record.message = ""
error[AU5101]: cannot prove integer result in range
 --> src/stats.au:16:31
   |
16 |         ensures self.total == old(self.total) + 1
   |                               ^
  = note: in `Summary.add` (overflow check)
  = note: counterexample: self.total = 9223372036854775807, len(self.skipped) = 0, len(self.by_service) = 1, len(self.errors_by_service) = 1, record.timestamp = "", variant of record.level = Error, record.service = "", record.message = ""
error[AU5101]: cannot prove integer result in range
 --> src/stats.au:17:9
   |
17 |         self.total += 1
   |         ^
  = note: in `Summary.add` (overflow check)
  = note: counterexample: self.total = 9223372036854775807, len(self.skipped) = 0, len(self.by_service) = 1, len(self.errors_by_service) = 1, record.timestamp = "", variant of record.level = Debug, record.service = "", record.message = ""
error[AU5101]: cannot prove integer result in range
 --> src/stats.au:26:27
   |
26 |             counts[key] = count + 1
   |                           ^
  = note: in `bump` (overflow check)
  = note: counterexample: len(counts) = 29178, key = "!0!"
error[AU5101]: cannot prove `ensures` clause `0 <= result.total and result.total <= len(text)`
 --> src/stats.au:43:13
   |
43 |     ensures 0 <= result.total and result.total <= len(text)
   |             ^
  = note: in `summarize` (ensures check)
  = note: counterexample: text = "A", variant of min_level = Debug
error[AU5101]: cannot prove integer result in range
 --> src/stats.au:51:5
   |
51 |     for number, line in enumerate(text.lines(), start=1):
   |     ^
  = note: in `summarize` (overflow check)
  = note: counterexample: text = "", variant of min_level = Debug
verified src/stats.au: 1 of 7 checks proved in 6 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
```

Most of these are the same complaint: a counter is incremented and nothing
in the code says how large it already is. The verifier is right about that.
A `Summary` whose `total` is already the largest `int64` would overflow on
the next record, and the counterexamples say exactly that. It is also true
that no log has nine quintillion lines, so this is a report to read and
decide about, not a bug to fix. We could bound the counters with a
`requires`, but then every caller would have to prove the bound, and
`summarize` can't, because it doesn't know how long its input is. The
`ensures` of `summarize` fails for the same reason: proving it would mean
following each count through the loop and through `add`. And the line
counter from `enumerate(..., start=1)` is a check the verifier doesn't
prove yet, as we saw in the parsing section.

That is the decision the `@trusted` lines record, so put them back. Each
names its reason, and a trusted function still keeps every check in its
body and its contract at run time. If the impossible log ever arrives,
`logscan` stops with an overflow diagnostic and does not print a wrong
count.

`report.au` and `main.au` finish the tour. `report.au`'s five checks are
proved, including its dictionary reads: each key comes from
`sorted(...keys())`, and the verifier knows that sorting a list keeps its
elements, so it can tell that each key is in the dictionary. `main.au` has
no checks of its own. With no path, `aura verify` checks every module of the
package, and with `--strict` it holds the whole tool to the bar every
listing in this book meets:

```console
$ aura verify --strict
verified src/config.au: 10 of 10 checks proved in 2 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
functions: 2 proved, 0 runtime-checked, 0 trusted, 0 failed
verified src/main.au: 0 of 0 checks proved in 3 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
functions: 3 proved, 0 runtime-checked, 0 trusted, 0 failed
verified src/records.au: 9 of 9 checks proved in 4 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
functions: 4 proved, 0 runtime-checked, 0 trusted, 0 failed
verified src/report.au: 5 of 5 checks proved in 2 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
functions: 2 proved, 0 runtime-checked, 0 trusted, 0 failed
verified src/stats.au: 1 of 1 checks proved in 6 functions (/usr/bin/z3 (Z3 version 5.3.3 - 64 bit))
functions: 1 proved, 0 runtime-checked, 3 trusted, 0 failed
verified 5 files: 25 of 25 checks proved in 17 functions; 0 failed, 0 not modeled, 0 undecided
functions: 12 proved, 0 runtime-checked, 3 trusted, 0 failed; 12 of 15 functions proved (80%)
```

That is a typical first pass over a project. The code that faces untrusted
input, the two parsers, is proved never to trap. Every public function states
what it promises. Three functions are trusted, and each says why in the
source, where the next reader will find it.

## The finished tool

Run the refactored program against the sample log. The counts are the same as
before the split, and the skipped lines now explain themselves:

```console
$ aura run src/main.au -- app.log
app.log: 9 records, 2 skipped

by level
  DEBUG       1
  INFO        4
  WARN        1
  ERROR       3

by service
  api         4
  db          2
  worker      3

errors by service
  api         1
  db          1
  worker      1

skipped line 7: expected at least 4 fields, found 3
skipped line 11: unknown level `NOTICE`
```

And as a native binary, which behaves the same and reads its arguments from
the real command line:

```console
$ aura build -o target/logscan src/main.au
aura: proved 25 of 25 checks at level `strict`, 12 functions from the proof cache
aura: built `target/logscan` with direct backend
$ ./target/logscan app.log --min-level ERROR
app.log: 3 records, 2 skipped

by level
  ERROR       3

by service
  api         1
  db          1
  worker      1

errors by service
  api         1
  db          1
  worker      1

skipped line 7: expected at least 4 fields, found 3
skipped line 11: unknown level `NOTICE`
```

There is plenty left you could add. A `--service` option would be a few lines
in `config` and one more check in `summarize`. Reading from standard input
when no path is given would use `io.read_line()` in a loop, and only `main`
would need to change. Parsing timestamps would let the report show a time
range. The structure we have now means each of these touches one or two
modules and comes with a place to put its tests.

## Summary

You've built a complete command-line tool in Aura. It reads its arguments with
`sys.args()` and a file with `fs.read_to_string`, keeps the `Result`-returning
work in `run` and leaves exit statuses to `main`, and parses untrusted text
into typed `Record` values at the boundary. Along the way you met ownership in
everyday code: views and `.clone()` for strings in a list, `own` keys for a
dictionary, and `mut self` for a method that updates counts. You saw the
choice between `T | None` for an absence with nothing to say and
`Result[T, E]` with an error enum when the caller needs a reason, and you
split the program into modules with deliberate `public` boundaries and a test
file for each. Then `aura verify` proved that neither parser can trap on any
input, and the few checks it can't prove are marked `@trusted`, each with its
reason.

Several helpers in this chapter took a value and did one fixed thing with it.
The next chapter is about values that *are* behavior: closures that capture
their surroundings, such as a filter that remembers the minimum level it was
built with, and decorators that wrap a function once so every call goes
through the same code.

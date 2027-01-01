# General Rust Suite Programs

The branch `codex/rust-suite-general` starts at
`6c3011a7e7745a4b86e072030e8c1dd091af0824` on
`origin/claude/project-thread-gc0d5n`. Its scope is 22 public coverage
programs followed by eight applications. The runner, decision rules,
compiler and standard library stay unchanged.

## Checks

Use the release build of Aura 0.19.0 with LLVM 22.1.2 and Z3 5.3.3.
The suite builds both Rust versions with Rust 1.95.0. The inputs come
from the generators in each program. The suite uses a fresh directory
per run and connects only to loopback addresses.

The C programs use a package manifest with explicit FFI permission.
Each suite entry points to its package's main file. The tests cover
seven input sizes including zero. Independent Python calculations use
Euclidean distance, logarithms, streaming CRC, shell pattern matching
and IPv4 network membership. The Linux and macOS targets use a 64-bit
C long. The zlib binding uses the system library under the zlib licence.

Plain builds keep checks on argument indexing, arithmetic over loop
results and conversions of foreign return values at runtime. The
verifier cannot bound those values. No verification flags were disabled.
All 15 binaries passed their seven known answers.

## Storage

All six storage cases use original code and deterministic inputs. Their
run_tests.py files compare the reported summaries and stored data with
independent Python models at sizes 1, 13 and check. The sort covers an
odd number of runs. Log rotation drops the oldest segment. The archive
has odd and even member lengths. Recovery ignores aborted transfers and
a final uncommitted transaction. The duplicate finder compares full
bytes, including same-size files with different contents. The mirror
handles same-size changes, additions and deletions over four revisions.

Full verification with Z3 5.3.3 proved 100 of 148 checks. The other
48 are runtime-checked. AU5101 covers arithmetic and bounds the
verifier could not infer. AU5104 marks unmodeled calls. AU5102
means the solver left the check undecided.

| Storage program | Proved | Runtime checks and reasons |
| --- | ---: | --- |
| external_sort | 18/25 | 7 for generator and count arithmetic, checksum and final run existence |
| log_rotation | 12/22 | 2 for counters, 6 for byte lengths and splitting, 2 undecided for duration parsing |
| archive_catalog | 19/31 | 6 for generator, size and count arithmetic, 6 for byte lengths, reads and fields |
| journal_replay | 22/32 | 10 for generator, parsed account indices, balances and totals |
| duplicate_files | 14/20 | 6 for generator arithmetic, parallel list lengths and totals |
| snapshot_sync | 15/18 | 2 for counters and 1 for directory reads |

All 18 binaries passed the three disk checks. All nine explicit contracts proved.

## Networking

The five TCP programs send one request at a time over loopback.
The proxy contacts a second service on misses. Each client measures
the interval from writing a complete line to receiving its reply.
A logical clock controls quotas, cache ages and leases so scheduling
cannot change the expected result. All code is original, under MIT.
Rust uses the standard library. The input generator starts at 97.

Each run_tests.py compares signed reply checksums, absolute totals and
event counts against a Python model. It checks a fixed answer at 256
requests and ordered latency percentiles on standard error. The ten
standalone Rust binaries passed at 1, 24, 97, 256, 1000, 20000 and
80000 requests with the --all option.

Plain Aura builds proved the input count preconditions. All five
programs passed the five default cases. No wrong answers appeared.
Implicit checks on split fields, arithmetic on parsed data, collection
accesses and conversion of the measured time remain runtime-checked.
The verifier does not model the TCP replies, split fields or the
duration conversion and cannot bound all intermediate arithmetic.

### Borrowed Commands

The first lease server read the command through a view. Building the
following program with plain `aura build` fails with AU2999. The compiler
reports inconsistent active loans at `decide_if_end_0`. The expected
output is 2. The server clones the command and leaves the protocol and
all input sizes unchanged.

```text
def decide(line: str, exists: bool) -> int64:
    parts = line.split(" ")
    view op = parts[0]
    if exists:
        if op == "RENEW":
            return 1
    if op == "ACQUIRE":
        return 2
    return 0


def main():
    print(decide("ACQUIRE a", true))
```

## Concurrency

Six concurrency workloads use generated data and the standard libraries.
The test programs compute independent sequential answers, including an
empty stream, one item, uneven work partitions and partial batches.
The Rust programs passed 66 output checks. All 12 Rust files passed rustfmt.

Each Aura program states an explicit contract. The verifier leaves implicit
arithmetic and bounds checks in place where queue values or loop results
are not bounded by the function inputs. For example, the sensor reader
does not know the range of every delta. The claim adjuster cannot prove
an upper bound on the number of jobs in a stream. Built-in loops also
leave some aggregate checks runtime-checked. No trusted annotations are
used in the six programs.

Plain builds on the branch proved all eight explicit checks at level
`contracts`. The six Aura binaries passed all 33 sequential reference cases.
Together with Rust this gives 99 comparisons. No wrong outputs were found.

## Coverage Gate

All 22 programs passed the suite's check input. The 12 benchmark
runner tests and five draw tests passed. Rustfmt checked all 44 files.
Calibration used a warm-up and three runs per Rust binary. The faster
median exceeded 50 ms in every case after increasing the sort, archive,
duplicate finder and mirror inputs. The runs use Linux x86-64 and a
temporary filesystem for benchmark data.

## Medium Times

The suite rotated all three versions after a warm-up. Times are medians
in milliseconds on this Linux Intel host. The runs column excludes the
warm-up. One run is a sample only. No other builds or benchmarks ran
during measurement. The last Rust column reports the expert binary.
The suite uses whichever Rust median is lower for the expert comparison.
Server timings depend on task placement. These are public programs.

| Program | Category | Aura | Ordinary Rust | Expert Rust | Runs | Check |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| `archive_catalog` | storage | 530.0 | 101.6 | 80.2 | 3 | Pass |
| `cache_proxy` | networking | 435.8 | 905.8 | 916.2 | 3 | Pass |
| `claim_pool` | concurrency | 582.4 | 909.8 | 104.6 | 3 | Pass |
| `dispatch_board` | concurrency | 9604.1 | 325.7 | 140.1 | 3 | Pass |
| `duplicate_files` | storage | 143.2 | 75.3 | 72.0 | 3 | Pass |
| `external_sort` | storage | 1430.0 | 599.0 | 123.0 | 3 | Pass |
| `journal_replay` | storage | 400.4 | 122.6 | 84.3 | 3 | Pass |
| `lease_server` | networking | 137.3 | 783.8 | 662.9 | 3 | Pass |
| `log_rotation` | storage | 120.4 | 97.9 | 86.4 | 3 | Pass |
| `metric_ingest` | networking | 767.8 | 651.4 | 599.6 | 3 | Pass |
| `packet_crc` | ffi | 213.6 | 266.9 | 164.3 | 3 | Pass |
| `parcel_router` | networking | 216.8 | 569.9 | 602.2 | 3 | Pass |
| `route_length` | ffi | 276.0 | 332.0 | 104.0 | 3 | Pass |
| `snapshot_sync` | storage | 149.2 | 112.2 | 103.6 | 3 | Pass |
| `sound_meter` | ffi | 460.5 | 480.1 | 115.1 | 3 | Pass |
| `token_gateway` | networking | 458.0 | 620.0 | 625.7 | 3 | Pass |
| `backup_filter` | ffi | 4096.5 | 3596.9 | 242.0 | 1 | Pass |
| `fleet_exchange` | concurrency | 644.4 | 2576.1 | 520.0 | 1 | Pass |
| `inventory_shards` | concurrency | 5567.0 | 11586.5 | 107.5 | 1 | Pass |
| `sensor_ingest` | concurrency | 2620.3 | 5674.5 | 126.1 | 1 | Pass |
| `subnet_report` | ffi | 3425.2 | 2290.7 | 287.9 | 1 | Pass |
| `trace_fanout` | concurrency | 42918.4 | 91492.3 | 766.7 | 1 | Pass |

## Correction to the Rust Versions

On 1 January 2027 the Rust versions of 12 programs were corrected. Aura runs
these programs on light tasks. Their Rust versions used one operating system
thread per task, blocking sockets and `std::sync::mpsc`. Most of their time
went to waking threads. On this host the old ordinary versions took 1.6 to 93
times as long as the corrected ones, so the earlier tables flatter Aura.
Ordinary Rust now uses Tokio tasks with the same number of tasks, queues and
messages. Expert Rust runs the socket programs on one thread.

These medium times replace the earlier rows. They use Aura at `f64d618b1`, on
another Intel host with 4 CPUs, after a warm-up and three runs.

| Program | Aura ms | Ordinary Rust ms | Expert Rust ms | Aura / ordinary |
| --- | ---: | ---: | ---: | ---: |
| `cache_proxy` | 193.4 | 146.6 | 126.5 | 1.32x |
| `claim_pool` | 506.0 | 393.2 | 91.7 | 1.29x |
| `fleet_exchange` | 511.5 | 256.9 | 649.8 | 1.99x |
| `inventory_shards` | 4,022.2 | 780.1 | 109.6 | 5.16x |
| `lease_server` | 147.5 | 112.3 | 95.1 | 1.31x |
| `message_broker` | 603.1 | 130.7 | 115.5 | 4.61x |
| `metric_ingest` | 197.1 | 121.4 | 99.8 | 1.62x |
| `parcel_router` | 143.7 | 111.4 | 96.6 | 1.29x |
| `sensor_ingest` | 2,138.4 | 2,571.5 | 122.3 | 0.83x |
| `session_service` | 753.9 | 74.8 | 63.5 | 10.08x |
| `token_gateway` | 149.2 | 111.0 | 94.5 | 1.34x |
| `trace_fanout` | 34,388.7 | 5,682.8 | 129.8 | 6.05x |

The feature tests `queue_worker_pipeline` and `task_many_small` had the same
fault and the same correction. Their Rust versions became about eight times
faster, so their sizes are eight times larger. Four ML programs that pass work
between threads spend 4% to 13% of their processor time in the kernel, so they
keep their threads.

## Application Checks

Each application has a specification and a Python test driver. Different
authors implemented Aura and Rust. The Rust author used the specification
and fixtures without looking at Aura. The ordinary method was compared
with the Aura code after implementation. The application tables give
medium wall times in milliseconds, with one warm-up and the indicated
number of measured runs. Each row uses the suite's rotating measure
function and plain release binaries on a quiet machine. The Rust versions
alone determine input sizes. These are local observations.

The full test drivers ran on all three binaries, including the Cargo
release versions. The suite's check mode verified the known result for
each program. The medium answers matched too. Plain builds verified the
explicit contracts. Implicit bounds and overflow checks remain at
runtime where the verifier cannot infer the contents of parsed data,
dictionary membership, queue limits, stack heights or accumulated totals.

### Message broker

The message broker keeps a branching command journal. RESTORE and ABORT
replay a prefix in a fresh broker. A ledger reconciles accepted IDs,
deliveries, counters and producer watermarks. Named snapshots can share
a prefix. Removing snapshots or restoring branches reclaims unreachable
records. The benchmark runs over one persistent loopback TCP connection.
Script tests exercise filters, quotas, routing, retained events, leases,
transfers, reports, transactions, branching snapshots and error handling.
A separate Python model predicts the result for four seeded runs.
The code, command traces and input generator are original MIT work.

The audit used a nested view of the producer name during a chronological
scan. Plain Aura 0.19 reported AU2999, inconsistent active loans. This
smaller case reports AU2999 on the same pattern with the message
"ends parent loan before its child". The expected result is true.
The audit reads the fields before branching and clones the producer name.

```text
class Event:
    producer: str
    sequence: int64

def valid(events: list[Event]) -> bool:
    mut previous: dict[str, int64] = {}
    for i in range(events.len()):
        view event = events[i]
        if event.sequence < 0:
            return false
        view producer = event.producer
        if producer in previous:
            if event.sequence <= previous[producer]:
                return false
        previous[producer.clone()] = event.sequence
    return true

def main():
    print(valid([Event(producer="east", sequence=1)]))
```

UNFILTER, UNBIND and BINDINGS on existing queues triggered AU4001 at
runtime, "a value was read after it moved out". The reduction below
should print Result.Err(busy). Forwarding the check through a method
on Box in the reduction and Mailbox in the application avoids the
erroneous move. This leaves the same scan and matching policy in place.

```text
class Bindings:
    entries: list[str]

    def uses(self, selector: str) -> bool:
        for entry in self.entries:
            if entry == selector:
                return true
        return false

class Box:
    routes: Bindings

class Broker:
    queues: dict[str, Box]
    selectors: dict[str, int64]

    def remove_filter(mut self, selector: str) -> Result[str, str]:
        for name in self.queues.keys():
            if self.queues[name].routes.uses(selector):
                return Result.Err("busy")
        _ = self.selectors.remove(selector)
        return Result.Ok("OK")

def main():
    mut broker = Broker(queues={"q": Box(routes=Bindings(entries=["urgent"]))},selectors={"urgent": 1})
    print(broker.remove_filter("urgent"))
```

The final source has 5,045 Aura lines and proved 17 of 17 contract
checks. Ordinary Rust matches the queue scans, delivery sort, filter
evaluation, decoded replies and journal replay. Expert Rust also has
direct checkpoints and partial delivery selection. All eight scripts
and four generated cases passed. The medium input has 4,096 events.

| Program | Category | Aura | Ordinary Rust | Expert Rust | Runs | Check |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| `message_broker` | networking | 23304.3 | 802.6 | 657.0 | 3 | Pass |

### Rill Compiler

The 5,013 Aura lines implement a typed language compiler, VM and source
tools. All 151 contract checks proved. The three implementations passed
61 source cases and five generated cases. The ordinary compiler also
binds types, folds constants, removes unreachable code, checks stack
types and initialization, computes liveness, assigns slots by interference,
packs and validates bytecode and executes with explicit frames. Rust
computes liveness per instruction and Aura per basic block. Expert Rust
uses a register machine. The input contains 5,000 pricing functions
and 160,000 top-level calls. The elapsed time is one run after warm-up.

Native Aura reports AU2999 for nested matches with early exits in
constant folding. The expected result below is 3. Separating the
constant calculation into a helper keeps evaluation errors deferred.

```text
class Expr:
    n: int64


def number(x: Expr) -> int64 | None:
    return x.n


def combine(x: own Expr, y: own Expr) -> Expr:
    return Expr(n=x.n + y.n)


def attempt(a: int64, b: int64) -> Result[int64, str]:
    if b == 0:
        return Result.Err("zero")
    return Result.Ok(a // b)


def simplify(x: int64, y: int64) -> Expr:
    mut left = Expr(n=x)
    right = Expr(n=y)
    match number(left):
        case int64 as a:
            if a == 0:
                return right
            match number(right):
                case int64 as b:
                    match attempt(a, b):
                        case Result.Ok(value):
                            return Expr(n=value)
                        case Result.Err(_):
                            pass
                case None:
                    pass
            if a == 1:
                return right
        case None:
            pass
    return combine(left, right)


def main():
    print(simplify(7, 2).n)
```

The native build also reports AU4001 at execution when copying a
nested field during a worklist walk. Calling through a method on Item
works. The expected result below is 1.

```text
class State:
    values: list[bool]

    def duplicate(self) -> State:
        return State(values=[value for value in self.values])


class Item:
    queued: bool
    state: State


class Work:
    entries: list[Item]
    pending: list[int64]

    def inspect(mut self):
        while not self.pending.is_empty():
            i = self.pending.pop()
            copy = self.entries[i].state.duplicate()
            print(copy.values.len())


def main():
    mut work = Work(entries=[Item(queued=true, state=State(values=[true]))],pending=[0])
    work.inspect()
```

| Program | Category | Aura | Ordinary Rust | Expert Rust | Runs | Check |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| `rill_compiler` | parsing | 332029.6 | 189.9 | 90.3 | 1 | Pass |

### Session Service

The service has 5,026 Aura lines and proved 21 of 21 contract checks.
All three versions passed account, depot, rental, audit and reporting
tests, including restart, torn tail repair, corruption rejection and
three generated inputs. The ordinary service uses the same scans,
grouping, ordering, request journal, flush and comparison of live and
recovered data. Expert Rust maintains indexes for names, outstanding
loans and prior reviews. It used more wall time than ordinary Rust
in this sample. The medium input has 500 rounds.

| Program | Category | Aura | Ordinary Rust | Expert Rust | Runs | Check |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| `session_service` | concurrency | 4467.1 | 287.9 | 318.8 | 3 | Pass |

### Settlement Simulator

The simulator has 5,013 Aura lines and proved 20 of 20 contract checks.
All three versions passed eleven scenarios and campaigns of 1, 12
and 121 days. The ordinary simulation uses the same grid, route searches,
production queues, cargo planning and turn order. Expert Rust reuses
governor routes, uses a sliding window for cargo and combines tile
checksum operations. The medium input runs 7,200 days.

The checker reports AU2001 for the index in this example. It should
print rain. The scenario code binds the list to a local before indexing.

```text
WEATHER = ["rain", "snow"]

def describe(i: int64) -> str:
    return WEATHER[i].clone()

def main():
    print(describe(0))
```

| Program | Category | Aura | Ordinary Rust | Expert Rust | Runs | Check |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| `settlement_sim` | collections | 22624.8 | 228.2 | 95.6 | 3 | Pass |

### Positional Search

#### Wrong result in the native timeline

After adding five documents, the query `TIMELINE 2000 2024 cats`
in tests/analysis.txt printed only `2010:1:1:3:1`. Both Rust versions
and the independent fixture expected
`2010:2:1:3:1;2011:2:1:3:2;2020:1:0:0:0`. The Aura interpreter
gave the expected rows on a standalone reduction of the loop. In the
native build an indexed field increment followed by a conditional
method call on the same bucket lost updates. The application borrows
one bucket for the whole update in observe. This keeps the workload
and query unchanged.

This smaller case printed 1 1, 0 1 and 0 0 and then exited with signal
11. The interpreter printed 2 1, 2 1 and 1 0, as expected.

```text
class Hit:
    score: int64

class Bucket:
    total: int64
    hits: int64

    def include(mut self, points: Hit):
        self.hits += points.score

def count(ids: list[int64], entries: dict[int64,int64], entries_list: list[Hit]):
    mut buckets = [Bucket(total=0,hits=0) for _ in range(3)]
    for i, id in enumerate(ids):
        buckets[id].total += 1
        match entries.get(i):
            case Lookup.Found(points):
                buckets[id].include(entries_list[points])
            case Lookup.Missing:
                pass
    for bucket in buckets:
        print(f"{bucket.total} {bucket.hits}")

def main():
    count([0,1,1,2,0], {0:0,1:1},[Hit(score=1),Hit(score=1)])
```

#### Reverse index validation

A view and a call in the condition below triggered AU2999, ending
the parent loan before the child. The expected output is true.
Testing the result in a local avoids it.

```text
class Row:
    name: str

class History:
    versions: list[Row]

def live(row: Row) -> bool:
    return row.name != ""

def valid(records: list[History]) -> bool:
    for i in range(records.len()):
        view history = records[i]
        if not live(history.versions[0]):
            return false
    return true

def main():
    print(valid([History(versions=[Row(name="abc")])]))
```

#### Token display

The token command raised AU4001 when reading the nested field through
a view. The expected lines are one and two. The interpreter prints
both. Delegating to a method on the article avoids the native error.

```text
class Field:
    words: list[str]

    def describe(self) -> str:
        return ",".join(self.words)

class Article:
    title: Field
    body: Field

class Record:
    versions: list[Article]

class Archive:
    records: list[Record]

    def tokens(self, id: int64, field: str) -> str:
        view article = self.records[id - 1].versions[0]
        if field == "title":
            return article.title.describe()
        return article.body.describe()

def main():
    item = Article(title=Field(words=["one"]), body=Field(words=["two"]))
    archive = Archive(records=[Record(versions=[item])])
    print(archive.tokens(1, "title"))
    print(archive.tokens(1, "body"))
```

#### Comparison

The 5,022 Aura lines proved all 33 contract checks. The test driver covers
five script files, generated documents, exact snapshot bytes, revisions
and invalid archives. Both ordinary implementations index title and
body positions, update postings incrementally, collect match evidence,
combine sets for Boolean expressions, rank matches and reload the index.
Aura uses a postfix plan and Rust uses a tree. Expert Rust caches posting
scores and restricts candidate sets.

Initially the Rust driver accepted an injected zero score. Both Rust
clients now retain an independent manifest and check membership, scores,
ordering, counts, vocabulary and facets against the generated articles,
matching the Aura client's checks. Repeating the injection caused the
driver to reject it. No synthetic replies appear in the timed runs.


The independent model matched the medium output for 1,024 documents.

| Program | Category | Aura | Ordinary Rust | Expert Rust | Runs | Check |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| `positional_search` | text | 22309.9 | 103.1 | 74.1 | 3 | Pass |

### Document layout

The document layout engine resolves styles and inline markup, wraps
words with a least-cost line breaking algorithm and paginates paragraphs,
tables, rules and figures. Display records drive search, editor movement,
coverage and print tools. A separate walk reconciles resolved source,
links, cell dimensions, line geometry and page transitions. Source,
metrics, tests and seeded article text are original MIT work. No external
font data is needed.

Plain Aura build proved 12 of 12 written checks. The test driver passed
111 file cases, three page comparisons and four generated counts checked
against an independent Python model. Five additional manual checks covered
blank pages, oversized keep groups, split tables, indentation and spacing.

#### Nested row traversal

A nested loop reading cell lengths while accumulating the word count
trapped with AU4001, direct runtime value lock was poisoned, or terminated
with a segmentation fault. This reduction builds and exits with status
139 here. Expected output is 3. The engine asks each row for its word
count and adds those counts.

```text
class Cell:
    words: list[str]

class Row:
    cells: list[Cell]

class Table:
    rows: list[Row]

class Count:
    words: int64

    def table(mut self, element: Table):
        for row in element.rows:
            for cell in row.cells:
                self.words += cell.words.len()

def main():
    row = Row(cells=[Cell(words=["a","b"]), Cell(words=["c"])])
    table = Table(rows=[row])
    mut counter = Count(words=0)
    counter.table(table)
    print(counter.words)
```

#### Parameter shadowing a module name

Plain build fails with AU2999 in label. The compiler treats the parameter's
anchor field as a callable value. The expected output is text and true
on separate lines. The layout engine uses element or original for the
parameter instead of source.

```text
# source.au
public def anchor(text: str) -> bool:
    return text != ""

# draft.au
public class Heading:
    public anchor: str

public def label(source: Heading) -> str:
    return source.anchor.clone()

# main.au
import source
import draft

def main():
    title = draft.Heading(anchor="text")
    print(draft.label(title))
    print(source.anchor("x"))

```

The final layout source has 5,046 Aura lines. Ordinary Rust uses
style dictionaries, the same backward dynamic program over all
fitting breaks, the same tie break, sequential pagination, geometry
and source consistency checks, and hashing of rendered output. Expert
Rust recognizes single-line fits and computes the checksum as it emits
display records.

The medium input contains 5,335 articles. Both Rust versions and
the Python model agree on 1,267 pages and checksum 538939278.
The suite's 1,800 second timeout expired during Aura warmup. A separate
pinned run was still running after 8 hours and 3 minutes when interrupted.
The Aura number below is a lower bound. Medium Aura output remains
unverified. The Rust times are medians of three calibration runs.
The standard check and application tests passed for all three binaries.
A configurable timeout would help with this case.

| Program | Category | Aura | Ordinary Rust | Expert Rust | Check |
| --- | --- | ---: | ---: | ---: | --- |
| `document_layout` | text | >28,980,000 | 186.8 | 79.8 | Pass |

### Revision Store

The 5,008 Aura lines implement history, branches, staging, shelves,
line alignment, merging, replay, path and history predicates, storage
and portable bundles. The tests include a byte-exact portable archive,
missing and invalid objects, recovery of pending conflicts, atomic
failure on a replay conflict and six generated inputs. A separate
100-commit trace checked 807 replies against a Python alignment model.
The first fast-forward fixture after squash assumed that the replaced
first commit was still an ancestor. The corrected setup starts at root.

Plain build proved 70 of 70 contract checks. Full verification across
25 files proved 349 of 569 checks. The remaining 220 stay at runtime.
The verifier cannot infer all object IDs, bounds or arithmetic ranges.
Six checks depend on sorted keys, comprehensions, split or byte
conversion that it does not model.

Both versions use the repository calls directly. The ordinary Rust
store also interns blobs, copies full snapshots, follows parents by
descending ID, computes line alignment by dynamic programming and
persists all snapshots as text. The first Rust driver formatted commands
in the timed loop. It was changed to use the typed operations with the
same inputs as Aura. Expert Rust shares sorted snapshots until a write
and stores differences from first parents.

The Python model matched the medium result for 2,000 rounds.

| Program | Category | Aura | Ordinary Rust | Expert Rust | Runs | Check |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| `revision_store` | storage | 15883.8 | 199.2 | 83.3 | 3 | Pass |

### DeskScript Interpreter

The 5,176 Aura lines implement an integer JavaScript dialect and run a
courier dispatch script with fresh state for each evaluation. A plain
build proved 19 of 19 contract checks. The test driver covers script
cases, syntax and runtime errors, the embedded dispatch program and
three generated counts. Aura also matched the Python model at 211
rounds. The code, workload and fixtures are original MIT work.

#### Locked receiver

A method call in a loop bound kept the receiver locked. Aura reported
AU2999 when the body mutated it. The expected list below is [1].
The interpreter reads the size into a local before the loop.

```text
class Bucket:
    entries: list[int64]
    def size(self) -> int64:
        return len(self.entries)

class Store:
    buckets: list[Bucket]
    arrays: list[list[int64]]

    def save(mut self, values: own list[int64]) -> int64:
        self.arrays.append(values)
        return len(self.arrays)

    def pairs(mut self, index: int64) -> list[int64]:
        mut result: list[int64] = []
        for i in range(self.buckets[index].size()):
            value = self.buckets[index].entries[i]
            result.append(self.save([i, value]))
        return result

def main():
    mut store = Store(buckets=[Bucket(entries=[10])], arrays=[])
    print(store.pairs(0))
```

#### Local shadowing the parser module

With a module-level list and a local named parser, checking main.au
triggered AU1101 during MIR lowering. The source should print 6.
The application names the variable reader.

```text
# parser.au
DATA = ["let"]

class Parser:
    n: int64

    def parse(self) -> int64:
        return self.n

public def parse(source: int64) -> int64:
    parser = Parser(n=source + len(DATA))
    return parser.parse()

# main.au
import parser

def main():
    print(parser.parse(5))
```

Ordinary Rust also parses once, interprets the tree with lexical
environments, stores mutable objects by identity, preserves property
order and uses a stable comparison sort. Expert Rust uses contiguous
binding arenas, resolves integer slots and reclaims call frames when
no closure was created.

The Python model matched the medium result for 384 rounds.

## Final Checks

All 30 suite checks and eight application test drivers passed on the
three implementations. All 17 suite script tests passed. The revision
store and interpreter timings used a restored workspace and rebuilt
Rust release binaries. The other timings preceded the interruption.
Peak memory was unavailable because the machine lacked /usr/bin/time.
Document layout is the only missing medium Aura result. No changes to
the runner, bar or draw rules are included.

### Interpreter Times

| Program | Category | Aura | Ordinary Rust | Expert Rust | Runs | Check |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| `script_interpreter` | interpreters | 111999.4 | 199.3 | 136.5 | 3 | Pass |

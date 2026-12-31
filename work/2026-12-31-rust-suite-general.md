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

# Native Performance Results

The [34 programs](2026-12-31-native-performance.csv) at `9205352f`
matched both Rust builds and the 0.19 cutoff `d99a2145`. The branch
includes the [private stack change](2026-12-31-seeded-stacks.md).
The interpreter experiment below is separate.

| Baseline | Median Aura time ratio | Aura wins | Largest ratio |
| --- | ---: | ---: | --- |
| Rust with overflow checks | 0.850 | 27 of 34 | 1.839, SQL engine |
| Release Rust | 0.838 | 24 of 34 | 1.736, spreadsheet |
| 0.19 cutoff | 0.697 | 29 of 34 | 3.095, pub/sub broker |

## Method

Each executable ran the check input and 11 timed repetitions of the
benchmark input. Each rotation changed the order. Timings include process
startup. Divide the medians within each program, then take the median
across programs. A smaller ratio favors Aura. The host ran Linux x86-64
on an Intel Xeon Platinum 8573C with Rust 1.95.0.
The [benchmark guide](../benchmarks/cross_language/README.md) covers
both Rust profiles.

The run pinned 28 programs to CPU 4. The HTTP API, HTTP stream, key-value
server, broker, task pool and streaming I/O used the available CPUs.
Excluding all five loopback programs, including the browser, gives
0.813 times checked Rust and 0.832 times release Rust across 29 programs.
Resampling the 11 rotations within each of the 34 programs gave 95%
intervals of 0.789 to 0.881 and 0.806 to 0.883 for the two medians.
These intervals describe variation on this host. The worst measured
ratios were below two, but their intervals extended above two.

## Broker Scheduling

The broker sends a command over loopback TCP and waits for its reply
before sending the next. In the branch run, five samples took 412 to
641 ms and six took 1,946 to 2,527 ms. Two of the 11 cutoff samples
took more than one second. That split put the two medians in different
groups.

A separate [64-run check](2026-12-31-broker-workers.csv) alternated
the two binaries on 50,000 commands. It used eight runs per build at
each of the default, one, two and four worker settings. The check
sampled Linux thread CPU time and recorded voluntary context switches
for the entire process. It counted workers using at least 50 ms of
CPU time. The following times include the sampling interval of up to
17 ms. All outputs matched.

| Active workers | Branch runs | Branch median | Cutoff runs | Cutoff median | Branch median voluntary switches |
| --- | ---: | ---: | ---: | ---: | ---: |
| One | 27 | 475 ms | 25 | 612 ms | 18 |
| Two | 5 | 2,238 ms | 7 | 2,615 ms | 100,123 |

One worker can alternate between the client and server locally. When
the tasks run on separate workers, the process makes about two voluntary
context switches per command. On the branch, median kernel CPU time rose
from 218 to 1,454 ms. Idle workers may take a new child after 20
microseconds. The placement can change between launches of one binary.

With `AURA_WORKERS=1` the branch took 481 ms and the cutoff took 582 ms
at the median. That setting is a diagnostic control. The comparison
above retains the default scheduler and all samples. A change to the
scheduler would also need tests of parallel workloads.

## Interpreter Experiment

The [tree-walking interpreter](../benchmarks/cross_language/interpreter/interpreter.au)
took 238.53 ms on the branch, 316.53 ms at the cutoff, 299.58 ms with
checked Rust and 291.62 ms with release Rust. Aura's MIR interpreter
matched native output and checked Rust at seven sizes up to 100. The
[tree traversal](2026-12-31-seeded-stacks.md) matched MIR and the sum
formula at 11 sizes up to 65,535.

The guest language stores eight variables in a dictionary. A separate
instrumented build counted 9,705,140 recursive reads and 4,148,275
mutable probes at input 20,000. The initial checks for fewer calls
failed. A prototype inlined guarded lookups in the generated LLVM code.
It checked confinement, representation and the entire packed key.
Writes also required unique, unobserved storage. Other cases called the
original helper. Every variant matched the branch and both Rust builds
at 18 sizes from 1 to 20,000. Timed binaries omitted the counters.

Trying only the preferred slot saved 2,215,908 read calls and 2,215,905
write probes. In 45 rotations the read variant took 1.051 times the
branch time and the write variant took 0.960. A vector comparison
against all eight slots handled displaced keys too. In another 45
rotations on CPU 4, it took 0.947 for reads, 0.893 for writes and
0.863 for both. The paired 95% interval for both was 0.853 to 0.878.
The unchanged program through the same extra LLVM passes took 1.008.

In 42 rotations on CPU 2, the combined variant took 198.59 ms against
232.31 ms on the branch. The paired ratio was 0.860 with an interval
from 0.847 to 0.868. The write variant alone won all 42 rotations at
a ratio of 0.865. It left eight calls for the initial insertions.
The combined variant still made 5,295,637 calls for recursive reads.
Using the runtime's string view to accept frozen keys removed the
remaining calls, but the combined ratio rose to 0.899. Counting fewer
calls alone did not predict the fastest code.

The branch keeps the tested runtime implementation. The prototypes
used private Rust layout offsets from this exact build. A portable
version should start with mutable probes and keep the storage checks
in the runtime or define a versioned layout. It needs tests for
snapshots, shared tables, observed entries, collisions, invalid text
and longer keys before it can replace a runtime call.

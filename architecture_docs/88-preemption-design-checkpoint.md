# Task Preemption

Use elapsed monotonic time at existing automatic yield points on both backends.
Charge each task 5 ms of running time across yields, excluding time on the
ready list. Reset the budget on expiry or a scheduler wait. A voluntary
yield and an early automatic yield still give local peers a turn.
An expired task goes behind ready work even when only remote queues have work.
No timer interrupts Rust, generated frames or a lock operation. Keep the
single-task native elision. Measure release binaries on identical inputs with
Callgrind and alternating wall-time runs.

## Ownership

Steal the right to dispatch a preempted task. Keep the physical stack on
its carrier thread. A scheduler worker owns a logical run queue and may
dispatch through another carrier. Never send a live corosensei stack,
Rust thread-local reference or native frame map across threads. A task
has one active dispatch and keeps its holder identity across scheduling.
A single worker keeps its ordinary FIFO rotation and reactor poll cadence.
With multiple workers the carrier polls on expiry, admits queued work or
steals an unstarted child, then returns the task to its ready list.
It publishes the task id in the same order as the local list. A thief
moves the oldest offered id to the list of grants under one lock.
The oldest grant can advance its task past other ready tasks. After
an advance, the carrier takes one task in first-in, first-out order.
This bounds the number of advances ahead of any local peer. If no thief
takes the offer, the carrier reclaims it when the task reaches the front.
Neither side waits for the other to run again. Children of the resumed
task go to the dispatch owner's inbox. A new slice expiry offers the
dispatch again.

Keep scheduling ownership separate from physical execution. Tasks
already sharing one carrier cannot run their stack frames in parallel.
Test migration by stealing a suspended dispatch from another thread,
checking lock ownership on resume and running the next child on the
thief. Age the budget in tests so progress checks depend on turns
instead of precise sleep durations.

## Blocking Operations

Use the existing reactor for timers and sockets and the blocking service
for synchronous work. Run explicitly marked blocking foreign calls through
a scheduler-aware boundary. Wait for completion before releasing buffers,
even on cancellation. Propagate submission and host errors to the caller.
Keep ordinary foreign calls synchronous for thread-affine libraries.

## Limits

No hard latency bound applies to a long basic block, host operation or
saturated service. Cancellation remains explicit. Exclude asynchronous
stack unwinding and signal handlers because they cannot preserve portable
cleanup and thread-local invariants.

## Cost

Compare Linux x86-64 release executables at `f931c6fd` with the combined
scheduler, host and foreign call changes. Use the `bench` arguments from
`benchmarks/cross_language/programs.json` and `AURA_WORKERS=4`.
Warm up each binary once and alternate which version runs first.
Check standard output on every run. Times include process startup.

| Single task | Callgrind before | Callgrind after | Median ms before | Median ms after |
| --- | ---: | ---: | ---: | ---: |
| nbody | 221,244,907 | 221,244,970 | 34.55 | 34.83 |
| bytecode_vm | 521,389,540 | 521,381,793 | 40.79 | 39.52 |
| hashing | 155,522,906 | 155,528,377 | 39.76 | 40.06 |

Count instructions once per binary. Measure wall time separately over
100 pairs pinned to one CPU. Instruction counts change by less than
0.004% and the largest median slowdown is 0.82%. The hello world
executable measures 1,224,856 bytes against 1,228,312 at baseline.

| Other workloads | Median ms before | Median ms after |
| --- | ---: | ---: |
| task_pool | 124.21 | 131.57 |
| pubsub_broker | 831.62 | 540.29 |
| file_io | 400.52 | 352.63 |

These 12 pairs run without CPU pinning on a shared host. Task pool
takes 5.9% longer in this sample. Scheduling and I/O times vary widely
between runs, so these medians do not predict a speedup.

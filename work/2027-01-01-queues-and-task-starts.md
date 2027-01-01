# Queues Of Plain Classes And Task Starts

Programs that pass class values through queues, or start many short tasks,
took 5 to 10 times as long as the same programs in Rust with Tokio.

## Results

Release builds on a cloud container with 4 CPUs, median of 9 runs:

| Program | Before (ms) | After (ms) | Rust (ms) |
| --- | ---: | ---: | ---: |
| `trace_fanout`, 200,000 events | 1,361 | 226 | 157 |
| `inventory_shards`, 600,000 orders | 594 | 169 | 89 |
| `task_many_small`, 200,000 tasks | 1,232 | 367 | 133 |

`queue_worker_pipeline` takes 102 ms, and 207 ms in Rust. It has no time from
before the change in a release build. In a build without link-time
optimization it went from 438 to 300 ms.

The times of the queue programs vary from run to run. They are lowest when one
worker runs both ends of a queue, and depend on which tasks another worker
takes.

## Changes

- A queue of a class or a tuple of numbers keeps its items as plain bytes, one
  after another. Native code puts and receives an item as its words. Before,
  each side made an object.
- A queue read from a list for a `put` is used where the list keeps it.
- A receive that finds an item no longer looks through the queue's producers,
  and the item's class says whether it could hold a queue.
- A start that names its function and passes every argument makes no function
  value. A start that leaves an argument to its default, or starts a stored
  function, works as before.
- A task's tuple of numbers is boxed in one call.
- The end of a task no longer copies its result to see whether it has ended.
- An idle worker looks for a child to steal only when one could be old enough.
  It used to look every few microseconds, which slowed the worker that started
  the children. One idle worker watches young children and the others sleep.
- A worker's pool of task stacks is trimmed only after 10 ms without use.
  Idle workers used to unmap the stacks that the next group needed again.

## Tried and left out

A task that found its queue empty polled it for 20 microseconds before it
waited. This helped `inventory_shards` by about 20 percent, but made
`tokio_channels` 2 times and `fleet_exchange` 5 times as slow, because there
one worker runs both ends. Polling only when the other end is on another
worker avoided that, and made `claim_pool` 20 percent slower.

## Similar programs

Before and after, in a build without link-time optimization, median of 5 runs:
`tokio_tasks` 457 to 371 ms, `claim_pool` 925 to 596, `fleet_exchange` 714 to
579. `tokio_channels`, `lease_server`, `dispatch_board`, `message_broker` and
`task_return_objects` stayed within 7 percent. Two more, over 15 runs:
`parcel_router` 116 to 120, and `shared_dict_with_lock` 125 to 145 with lowest
times of 110 and 90. The latter depends on how many workers take part.

## Still slow

One short task costs about 1.8 microseconds from start to result, and about
0.7 in Rust. What is left is spread over many small steps: the task's state,
its arguments' boxes, and its result's box.

# 0275. Task Time Slices

Accepted.

Use a 5 ms elapsed slice checked at compiler scheduling points.
Count time spent running across early yields. Exclude time spent on the
ready list. Renew the budget at a scheduler wait or when the slice ends.
An expired slice returns control to the scheduler even without local peers.
The scheduler polls for wakeups and checks other queues before the task
runs again. Neither backend promises an execution order or a maximum
delay between checks.

Separate logical worker assignment from stack ownership. Keep the stack
on its carrier so cached thread-local addresses remain valid. Scheduling
does not transfer ownership of a held Shared lock or inspect cancellation.

A worker can steal the next dispatch of a preempted task. It grants the
turn back to the original carrier and receives subsequent child work on
its own queue. The oldest such grant can move its task to the front.
After an advance the carrier takes one task in first-in, first-out order
so new grants cannot starve a local peer.

Two stacks on one carrier still run in turn. This avoids
sending suspended Rust frames between operating system threads, where
cached thread-local pointers could access another thread's state.
